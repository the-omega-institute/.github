//! Bounded public workflow context, collected outside the model sandbox.
use crate::{Read, Result, require};
use serde_json::{Value, json};

fn metadata(owner: &str, run: &Value) -> Result<Value> {
    for path in ["repository", "head_repository"] {
        require(
            run[path]["full_name"].as_str().is_none_or(|s| s == owner),
            "foreign workflow receipt",
        )?;
    }
    let id = run["id"].as_u64().ok_or("invalid workflow run id")?;
    let mut result =
        json!({"run_id":id,"url":format!("https://github.com/{owner}/actions/runs/{id}")});
    result["identity_scope"] =
        "GitHub workflow run; checkout steps may select another revision".into();
    for (source, target) in [
        ("head_sha", "source_commit"),
        ("head_branch", "source_branch"),
        ("path", "path"),
        ("status", "status"),
        ("conclusion", "conclusion"),
        ("event", "event"),
        ("run_attempt", "run_attempt"),
        ("created_at", "created_at"),
        ("updated_at", "updated_at"),
        ("run_started_at", "run_started_at"),
    ] {
        result[target] = run[source].clone();
    }
    Ok(result)
}

fn with_jobs(owner: &str, run: &Value, reader: &mut impl Read) -> Result<Value> {
    let mut result = metadata(owner, run)?;
    let id = result["run_id"].as_u64().unwrap();
    let jobs = reader.json(&format!(
        "https://api.github.com/repos/{owner}/actions/runs/{id}/jobs?per_page=100"
    ));
    let Ok(jobs) = jobs else {
        result["jobs_error"] = "workflow job metadata unavailable".into();
        return Ok(result);
    };
    let Some(rows) = jobs["jobs"].as_array() else {
        result["jobs_error"] = "workflow job inventory missing".into();
        return Ok(result);
    };
    result["job_inventory_limited"] =
        (rows.len() >= 100 || jobs["total_count"].as_u64() != Some(rows.len() as u64)).into();
    for (field, active) in [("failed_jobs", false), ("active_jobs", true)] {
        let selected: Vec<_> = rows
            .iter()
            .filter(|j| {
                if active {
                    matches!(
                        j["status"].as_str(),
                        Some("in_progress" | "queued" | "waiting" | "pending" | "requested")
                    )
                } else {
                    matches!(
                        j["conclusion"].as_str(),
                        Some(
                            "failure"
                                | "timed_out"
                                | "cancelled"
                                | "action_required"
                                | "startup_failure"
                        )
                    )
                }
            })
            .collect();
        result[format!("{field}_omitted")] = selected.len().saturating_sub(12).into();
        result[field] = selected.into_iter().take(12).map(|j| {
            let steps: Vec<_> = j["steps"].as_array().into_iter().flatten().filter(|s| if active {s["status"]=="in_progress"} else {s["conclusion"]=="failure"}).collect();
            let mut job = json!({"id":j["id"],"name":j["name"],"status":j["status"],"conclusion":j["conclusion"],"started_at":j["started_at"],"completed_at":j["completed_at"],"steps_omitted":steps.len().saturating_sub(12)});
            job[if active {"active_steps"} else {"failed_steps"}] = steps.into_iter().take(12).map(|s|json!({"name":s["name"],"number":s["number"],"started_at":s["started_at"]})).collect();
            job
        }).collect();
    }
    Ok(result)
}

fn recent_url(prefix: &str, url: &str) -> Result<String> {
    let suffix = url.strip_prefix(prefix).ok_or("foreign workflow source")?;
    let (workflow, query) = suffix
        .split_once("/runs")
        .ok_or("invalid workflow source")?;
    require(
        !workflow.is_empty()
            && workflow
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            && !workflow.contains("..")
            && (query.is_empty() || query.starts_with('?')),
        "invalid workflow identifier",
    )?;
    let mut result = format!("{prefix}{workflow}/runs?per_page=12");
    // Retain the caller's event and branch scope, while allowing recent failed,
    // active and cancelled runs alongside the old successful freshness receipt.
    for pair in query.trim_start_matches('?').split('&') {
        if let Some((name, value)) = pair.split_once('=')
            && matches!(name, "event" | "branch")
        {
            require(
                !value.is_empty()
                    && value
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_./%".contains(&b)),
                "invalid workflow query scope",
            )?;
            result.push('&');
            result.push_str(pair);
        }
    }
    Ok(result)
}

pub fn evidence(check: &Value, body: &Value, reader: &mut impl Read) -> Result<Value> {
    let owner = check["owner"].as_str().ok_or("owner missing")?;
    let url = check["url"].as_str().ok_or("probe URL missing")?;
    let prefix = format!("https://api.github.com/repos/{owner}/actions/workflows/");
    require(
        url.starts_with(&prefix),
        "probe is not a registered workflow source",
    )?;
    let run = body["workflow_runs"]
        .as_array()
        .and_then(|r| r.first())
        .ok_or("workflow receipt missing")?;
    let mut result = with_jobs(owner, run, reader)?;
    if check["timestamp"].is_string() {
        let context = (|| -> Result<Value> {
            let recent = reader.json(&recent_url(&prefix, url)?)?;
            let rows = recent["workflow_runs"]
                .as_array()
                .ok_or("recent workflow inventory missing")?;
            let mut context = json!({"recent_runs":rows.iter().take(12).map(|r| metadata(owner,r)).collect::<Result<Vec<_>>>()?,"recent_inventory_limited":rows.len()>=12 || recent["total_count"].as_u64().is_some_and(|n|n>rows.len() as u64)});
            if let Some(active) = rows.iter().take(12).find(|r| r["status"] == "in_progress") {
                context["active_run"] = with_jobs(owner, active, reader)?;
            }
            if let Some(failure) = rows.iter().take(12).find(|r| {
                r["status"] == "completed"
                    && matches!(
                        r["conclusion"].as_str(),
                        Some("failure" | "timed_out" | "action_required" | "startup_failure")
                    )
            }) {
                context["latest_failed_run"] = with_jobs(owner, failure, reader)?;
            }
            Ok(context)
        })();
        match context {
            Ok(context) => result
                .as_object_mut()
                .unwrap()
                .extend(context.as_object().unwrap().clone()),
            Err(_) => {
                result["recent_context_error"] =
                    "recent workflow context unavailable; original receipt retained".into()
            }
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Response, inspect};
    use chrono::{DateTime, Utc};
    use std::collections::BTreeMap;

    const URL: &str = "https://api.github.com/repos/org/site/actions/workflows/publish.yml/runs?status=success&event=schedule&per_page=1";
    const RECENT: &str = "https://api.github.com/repos/org/site/actions/workflows/publish.yml/runs?per_page=12&event=schedule";
    #[derive(Default)]
    struct Source {
        values: BTreeMap<String, Value>,
        reads: Vec<String>,
    }
    impl Read for Source {
        fn get(&mut self, url: &str) -> Result<Response> {
            self.reads.push(url.into());
            Ok(Response {
                bytes: serde_json::to_vec(self.values.get(url).ok_or("missing fixture")?)?,
                content_type: "application/json".into(),
            })
        }
    }
    fn now() -> DateTime<Utc> {
        "2026-12-08T08:00:00Z".parse().unwrap()
    }
    fn run(id: u64, status: &str, conclusion: Value) -> Value {
        json!({"id":id,"repository":{"full_name":"org/site"},"head_repository":{"full_name":"org/site"},"head_sha":id.to_string(),"status":status,"conclusion":conclusion,"updated_at":"2026-12-06T21:36:14Z","created_at":"2026-12-06T18:27:16Z","run_started_at":"2026-12-06T18:38:37Z","event":"schedule","path":".github/workflows/publish.yml","private_env":"never-forward-this"})
    }
    fn jobs(id: u64) -> String {
        format!("https://api.github.com/repos/org/site/actions/runs/{id}/jobs?per_page=100")
    }
    fn config() -> Value {
        json!({"schema":crate::SCHEMA,"repository":"org/site","targets":{"org/site":{"paths":["src/"],"verify":[["test"]]}},"checks":[{"id":"freshness","kind":"json","owner":"org/site","url":URL,"equals":{"workflow_runs.0.conclusion":"success"},"timestamp":"workflow_runs.0.updated_at","max_age_seconds":10800}],"browser":[]})
    }
    fn source() -> Source {
        Source {
            values: BTreeMap::from([
                (
                    URL.into(),
                    json!({"workflow_runs":[run(42,"completed",json!("success"))]}),
                ),
                (jobs(42), json!({"total_count":0,"jobs":[]})),
                (
                    RECENT.into(),
                    json!({"total_count":100,"workflow_runs":[run(50,"pending",Value::Null),run(49,"in_progress",Value::Null),run(48,"completed",json!("cancelled")),run(47,"completed",json!("failure")),run(42,"completed",json!("success"))]}),
                ),
                (
                    jobs(49),
                    json!({"total_count":1,"jobs":[{"id":1,"name":"publish","status":"in_progress","conclusion":null,"steps":[{"name":"Publish checked projections","number":12,"status":"in_progress","private_env":"never-forward-this"}]}]}),
                ),
                (
                    jobs(47),
                    json!({"total_count":1,"jobs":[{"id":2,"name":"publish","status":"completed","conclusion":"failure","steps":[{"name":"Exact public readback","number":19,"conclusion":"failure"}]}]}),
                ),
            ]),
            reads: Vec::new(),
        }
    }
    #[test]
    fn stale_success_carries_timestamps_active_work_and_the_actual_recent_failure() {
        let mut source = source();
        let observed = inspect(&config(), &json!([]), &mut source, now()).unwrap();
        assert_eq!(observed["state"], "anomaly");
        let evidence = &observed["observations"][0]["evidence"];
        assert_eq!(evidence["run_id"], 42);
        assert_eq!(evidence["updated_at"], "2026-12-06T21:36:14Z");
        assert_eq!(evidence["active_run"]["run_id"], 49);
        assert_eq!(evidence["active_run"]["failed_jobs"], json!([]));
        assert_eq!(
            evidence["active_run"]["active_jobs"][0]["active_steps"][0]["name"],
            "Publish checked projections"
        );
        assert_eq!(evidence["latest_failed_run"]["run_id"], 47);
        assert_eq!(
            evidence["latest_failed_run"]["failed_jobs"][0]["failed_steps"][0]["name"],
            "Exact public readback"
        );
        assert_eq!(evidence["recent_inventory_limited"], true);
        assert!(!observed.to_string().contains("never-forward-this"));
        assert_eq!(source.reads.len(), 5);
    }
    #[test]
    fn unavailable_recent_context_retains_the_original_failure_and_incident_identity() {
        let complete = inspect(&config(), &json!([]), &mut source(), now()).unwrap();
        let mut missing = source();
        missing.values.remove(RECENT);
        let observed = inspect(&config(), &json!([]), &mut missing, now()).unwrap();
        assert_eq!(observed["fingerprint"], complete["fingerprint"]);
        assert_eq!(observed["state"], "anomaly");
        let evidence = &observed["observations"][0]["evidence"];
        assert_eq!(evidence["updated_at"], "2026-12-06T21:36:14Z");
        assert!(evidence["recent_context_error"].is_string());
        let mut missing = source();
        missing.values.remove(&jobs(42));
        let observed = inspect(&config(), &json!([]), &mut missing, now()).unwrap();
        assert!(observed["observations"][0]["evidence"]["jobs_error"].is_string());
        assert!(observed["observations"][0]["evidence"]["latest_failed_run"].is_object());
    }
    #[test]
    fn foreign_or_arbitrary_workflow_routes_are_not_followed() {
        assert!(
            recent_url(
                "https://api.github.com/repos/org/site/actions/workflows/",
                "https://evil.invalid/publish.yml/runs"
            )
            .is_err()
        );
        assert!(
            recent_url(
                "https://api.github.com/repos/org/site/actions/workflows/",
                "https://api.github.com/repos/org/site/actions/workflows/../runs"
            )
            .is_err()
        );
        let mut source = source();
        source.values.get_mut(RECENT).unwrap()["workflow_runs"][0]["head_repository"]["full_name"] =
            "foreign/fork".into();
        let observed = inspect(&config(), &json!([]), &mut source, now()).unwrap();
        assert!(observed["observations"][0]["evidence"]["recent_context_error"].is_string());
        assert_eq!(source.reads.len(), 3);
    }
    #[test]
    fn job_and_step_context_is_bounded_and_reports_omissions() {
        let mut source = source();
        let steps: Vec<_> = (0..20)
            .map(|n| json!({"name":"failed","number":n,"conclusion":"failure"}))
            .collect();
        let rows: Vec<_> = (0..20)
            .map(|n| json!({"id":n,"name":"job","conclusion":"failure","steps":steps}))
            .collect();
        source
            .values
            .insert(jobs(47), json!({"total_count":21,"jobs":rows}));
        let observed = inspect(&config(), &json!([]), &mut source, now()).unwrap();
        let failed = &observed["observations"][0]["evidence"]["latest_failed_run"];
        assert_eq!(failed["job_inventory_limited"], true);
        assert_eq!(failed["failed_jobs"].as_array().unwrap().len(), 12);
        assert_eq!(failed["failed_jobs_omitted"], 8);
        assert_eq!(
            failed["failed_jobs"][0]["failed_steps"]
                .as_array()
                .unwrap()
                .len(),
            12
        );
        assert_eq!(failed["failed_jobs"][0]["steps_omitted"], 8);
    }
}
