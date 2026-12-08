//! Recover an interrupted reservation chain only from complete, unpaid attempts.
use crate::{Result, SCHEMA, require};
use chrono::{DateTime, Duration, Utc};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub trait HistoryRead {
    fn api(&mut self, path: &str) -> Result<Value>;
    fn observation(&mut self, artifact: u64) -> Result<Value>;
}

pub fn load(
    source: &mut impl HistoryRead,
    repo: &str,
    current: u64,
    attempt: u64,
    now: DateTime<Utc>,
) -> Result<Value> {
    let prefix = format!("repos/{repo}/actions/");
    // Both admission constraints expire within 24 hours. Include clock skew;
    // never infer an empty budget merely from a healthy page or a skipped job.
    let cutoff = now - Duration::hours(24) - Duration::minutes(5);
    let mut receipts = Vec::new();
    let mut previous_id = current + 1;
    for page in 1..=3 {
        let listing = source.api(&format!(
            "{prefix}workflows/display-monitor.yml/runs?per_page=100&page={page}"
        ))?;
        let mut runs = listing["workflow_runs"]
            .as_array()
            .ok_or("missing workflow history")?
            .clone();
        let exhausted = runs.len() < 100;
        if page == 1 && attempt > 1 {
            runs.insert(
                0,
                json!({"id":current,"run_attempt":attempt-1,"status":"completed"}),
            );
        }
        for prior in runs {
            let id = prior["id"].as_u64().ok_or("invalid history run")?;
            if id > current
                || id == current && prior["run_attempt"].as_u64().unwrap_or(1) >= attempt
            {
                continue;
            }
            require(id < previous_id, "unordered workflow history")?;
            previous_id = id;
            require(
                prior["status"] == "completed",
                "prior monitor is still active",
            )?;
            let prior_attempt = prior["run_attempt"].as_u64().ok_or("missing run attempt")?;
            require(
                (1..=10).contains(&prior_attempt),
                "attempt inventory exceeds bound",
            )?;
            let assets = source.api(&format!("{prefix}runs/{id}/artifacts?per_page=100"))?;
            let assets = assets["artifacts"]
                .as_array()
                .ok_or("missing artifact inventory")?;
            require(assets.len() < 100, "artifact inventory may be truncated")?;
            for n in (1..=prior_attempt).rev() {
                let expected = format!("monitor-input-{id}-{n}");
                let matches: Vec<_> = assets.iter().filter(|a| a["name"] == expected).collect();
                require(matches.len() <= 1, "ambiguous reservation artifact")?;
                let Some(entry) = matches.first() else {
                    let jobs =
                        source.api(&format!("{prefix}runs/{id}/attempts/{n}/jobs?per_page=100"))?;
                    let jobs = complete_jobs(&jobs)?;
                    // A cancelled pending run has never inspected or reserved.
                    // Once any job starts, missing evidence remains a hard gap.
                    require(jobs.is_empty(), "prior reservation artifact missing")?;
                    receipts.push(json!({"run_id":id,"attempt":n,"state":"never_started","jobs_sha256":format!("{:x}",Sha256::digest(serde_json::to_vec(&jobs)?))}));
                    require(
                        receipts.len() <= 300,
                        "recovery receipt inventory exceeds bound",
                    )?;
                    continue;
                };
                require(
                    entry["expired"] != true,
                    "prior reservation artifact expired",
                )?;
                let artifact = entry["id"].as_u64().ok_or("missing artifact id")?;
                let old = source.observation(artifact)?;
                require(
                    old["repository"] == repo && old["schema"] == SCHEMA,
                    "foreign history",
                )?;
                if let Some(budget) = old.get("model_budget") {
                    require(
                        old.get("model_budget_error").is_none(),
                        "ambiguous model budget",
                    )?;
                    // This complete ledger already includes every earlier slot,
                    // including reservations whose repair never started.
                    return Ok(budget.clone());
                }
                if old.get("model_budget_error").is_none() {
                    require(
                        old["state"] == "healthy",
                        "legacy anomaly has no reservation",
                    )?;
                    return Ok(json!({"schema":"display-monitor-budget.v1","reservations":[]}));
                }
                require(
                    old["model_allowed"] == false,
                    "failed history may have admitted work",
                )?;
                let jobs =
                    source.api(&format!("{prefix}runs/{id}/attempts/{n}/jobs?per_page=100"))?;
                let jobs = complete_jobs(&jobs)?;
                let repairs: Vec<_> = jobs
                    .iter()
                    .filter(|j| {
                        j["name"]
                            .as_str()
                            .is_some_and(|s| s == "repair" || s.ends_with("/ repair"))
                    })
                    .collect();
                require(
                    !repairs.is_empty()
                        && repairs
                            .iter()
                            .all(|j| j["status"] == "completed" && j["conclusion"] == "skipped"),
                    "unreconciled model execution",
                )?;
                let observed = DateTime::parse_from_rfc3339(
                    old["observed_at"]
                        .as_str()
                        .ok_or("missing observation time")?,
                )?
                .with_timezone(&Utc);
                require(
                    observed <= now + Duration::minutes(5),
                    "future history observation",
                )?;
                receipts.push(json!({"run_id":id,"attempt":n,"artifact_id":artifact,"observation_canonical_sha256":format!("{:x}",Sha256::digest(serde_json::to_vec(&old)?)),"jobs_sha256":format!("{:x}",Sha256::digest(serde_json::to_vec(&jobs)?)),"observed_at":old["observed_at"]}));
                require(
                    receipts.len() <= 300,
                    "recovery receipt inventory exceeds bound",
                )?;
                // Reruns cannot seed recovery: their creation time does not
                // locate earlier attempts. Keep reading their original attempt.
                if n == 1 && prior_attempt == 1 && observed <= cutoff {
                    let created = DateTime::parse_from_rfc3339(
                        prior["created_at"]
                            .as_str()
                            .ok_or("missing run creation time")?,
                    )?
                    .with_timezone(&Utc);
                    require(
                        created <= cutoff,
                        "history boundary does not cover the budget window",
                    )?;
                    return Ok(
                        json!({"schema":"display-monitor-budget.v1","reservations":[],"reconciliation":{"schema":"display-monitor-history-reconciliation.v1","repository":repo,"checked_at":now.to_rfc3339(),"covered_since":observed.to_rfc3339(),"reason":"Every saved observation in the budget window denied model admission and every repair was independently confirmed skipped.","receipts":receipts}}),
                    );
                }
            }
        }
        require(
            !exhausted,
            "no complete reservation history or covered quiet window",
        )?;
    }
    Err("reservation recovery exceeds 300 runs; reconciliation required".into())
}

fn complete_jobs(value: &Value) -> Result<&Vec<Value>> {
    let jobs = value["jobs"].as_array().ok_or("missing prior jobs")?;
    require(
        value["total_count"].as_u64() == Some(jobs.len() as u64) && jobs.len() < 100,
        "incomplete job inventory",
    )?;
    Ok(jobs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    const REPO: &str = "org/catalog";
    const PREFIX: &str = "repos/org/catalog/actions/";
    #[derive(Default)]
    struct Source {
        api: BTreeMap<String, Value>,
        observations: BTreeMap<u64, Value>,
    }
    impl HistoryRead for Source {
        fn api(&mut self, path: &str) -> Result<Value> {
            self.api
                .remove(path)
                .ok_or_else(|| format!("unexpected read: {path}").into())
        }
        fn observation(&mut self, artifact: u64) -> Result<Value> {
            self.observations
                .remove(&artifact)
                .ok_or("missing test observation".into())
        }
    }
    fn now() -> DateTime<Utc> {
        "2026-12-08T12:00:00Z".parse().unwrap()
    }
    fn run(id: u64, at: DateTime<Utc>) -> Value {
        json!({"id":id,"run_attempt":1,"status":"completed","created_at":at.to_rfc3339()})
    }
    fn listing(source: &mut Source, page: usize, runs: Vec<Value>) {
        source.api.insert(
            format!("{PREFIX}workflows/display-monitor.yml/runs?per_page=100&page={page}"),
            json!({"workflow_runs":runs}),
        );
    }
    fn failed(source: &mut Source, id: u64, at: DateTime<Utc>) -> Value {
        let row = run(id, at);
        source.api.insert(
            format!("{PREFIX}runs/{id}/artifacts?per_page=100"),
            json!({"artifacts":[{"id":id,"name":format!("monitor-input-{id}-1"),"expired":false}]}),
        );
        source.observations.insert(id, json!({"schema":SCHEMA,"repository":REPO,"observed_at":at.to_rfc3339(),"state":"anomaly","model_allowed":false,"model_budget_error":"history temporarily unavailable"}));
        source.api.insert(format!("{PREFIX}runs/{id}/attempts/1/jobs?per_page=100"), json!({"total_count":1,"jobs":[{"id":id,"name":"monitor / repair","status":"completed","conclusion":"skipped"}]}));
        row
    }
    fn recoverable() -> Source {
        let mut source = Source::default();
        let recent = failed(&mut source, 9, now() - Duration::hours(1));
        let boundary = failed(&mut source, 8, now() - Duration::hours(25));
        listing(&mut source, 1, vec![recent, boundary]);
        source
    }
    #[test]
    fn a_full_quiet_window_recovers_and_retains_evidence_without_a_fabricated_slot() {
        let budget = load(&mut recoverable(), REPO, 10, 1, now()).unwrap();
        assert_eq!(budget["reservations"], json!([]));
        assert_eq!(
            budget["reconciliation"]["receipts"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(budget["reconciliation"]["receipts"][0]["artifact_id"], 9);
        let first = crate::reserve(
            json!({"state":"anomaly","fingerprint":"incident"}),
            Some(&budget),
            "10",
            "1",
            true,
            now(),
        )
        .unwrap();
        assert_eq!(first["model_allowed"], true);
        assert_eq!(
            first["model_budget"]["reconciliation"],
            budget["reconciliation"]
        );
        let repeat = crate::reserve(
            first.clone(),
            Some(&first["model_budget"]),
            "11",
            "1",
            true,
            now(),
        )
        .unwrap();
        assert_eq!(repeat["model_allowed"], false);
    }
    #[test]
    fn complete_ledgers_preserve_reservations_even_when_no_repair_started() {
        let mut source = recoverable();
        let budget = json!({"schema":"display-monitor-budget.v1","reservations":[{"run_id":"9","attempt":"1","incident":"incident","at":now().to_rfc3339()}]});
        let observation = source.observations.get_mut(&9).unwrap();
        observation
            .as_object_mut()
            .unwrap()
            .remove("model_budget_error");
        observation["model_budget"] = budget.clone();
        let loaded = load(&mut source, REPO, 10, 1, now()).unwrap();
        assert_eq!(loaded, budget);
        assert_eq!(
            crate::reserve(
                json!({"state":"anomaly","fingerprint":"incident"}),
                Some(&loaded),
                "10",
                "1",
                true,
                now()
            )
            .unwrap()["model_allowed"],
            false
        );
    }
    #[test]
    fn an_error_cannot_hide_admitted_or_executed_model_work() {
        let mut source = recoverable();
        source.observations.get_mut(&9).unwrap()["model_allowed"] = true.into();
        assert!(load(&mut source, REPO, 10, 1, now()).is_err());
        for conclusion in ["failure", "success", "cancelled", "timed_out"] {
            let mut source = recoverable();
            source
                .api
                .get_mut(&format!("{PREFIX}runs/9/attempts/1/jobs?per_page=100"))
                .unwrap()["jobs"][0]["conclusion"] = conclusion.into();
            assert!(load(&mut source, REPO, 10, 1, now()).is_err());
        }
    }
    #[test]
    fn missing_expired_foreign_and_incomplete_evidence_stays_closed() {
        let mut source = recoverable();
        source
            .api
            .get_mut(&format!("{PREFIX}runs/9/artifacts?per_page=100"))
            .unwrap()["artifacts"] = json!([]);
        assert!(load(&mut source, REPO, 10, 1, now()).is_err());
        let mut source = recoverable();
        source
            .api
            .get_mut(&format!("{PREFIX}runs/9/artifacts?per_page=100"))
            .unwrap()["artifacts"][0]["expired"] = true.into();
        assert!(load(&mut source, REPO, 10, 1, now()).is_err());
        let mut source = recoverable();
        source.observations.get_mut(&9).unwrap()["repository"] = "org/other".into();
        assert!(load(&mut source, REPO, 10, 1, now()).is_err());
        let mut source = recoverable();
        source
            .api
            .get_mut(&format!("{PREFIX}runs/9/attempts/1/jobs?per_page=100"))
            .unwrap()["total_count"] = 2.into();
        assert!(load(&mut source, REPO, 10, 1, now()).is_err());
    }
    #[test]
    fn a_short_window_or_future_observation_cannot_seed_an_empty_ledger() {
        let mut source = Source::default();
        let recent = failed(&mut source, 9, now() - Duration::hours(24));
        listing(&mut source, 1, vec![recent]);
        assert!(load(&mut source, REPO, 10, 1, now()).is_err());
        let mut source = recoverable();
        source.observations.get_mut(&9).unwrap()["observed_at"] =
            (now() + Duration::minutes(6)).to_rfc3339().into();
        assert!(load(&mut source, REPO, 10, 1, now()).is_err());
    }
    #[test]
    fn a_rerun_keeps_its_original_reserved_attempt() {
        let mut source = Source::default();
        failed(&mut source, 10, now());
        let old = source.observations.get_mut(&10).unwrap();
        old.as_object_mut().unwrap().remove("model_budget_error");
        old["model_budget"] = json!({"schema":"display-monitor-budget.v1","reservations":[{"run_id":"10","attempt":"1","incident":"x","at":now().to_rfc3339()}]});
        listing(
            &mut source,
            1,
            vec![json!({"id":10,"run_attempt":2,"status":"in_progress"})],
        );
        let budget = load(&mut source, REPO, 10, 2, now()).unwrap();
        assert_eq!(budget["reservations"][0]["run_id"], "10");
        assert_eq!(
            crate::reserve(
                json!({"state":"anomaly","fingerprint":"new"}),
                Some(&budget),
                "10",
                "2",
                true,
                now()
            )
            .unwrap()["model_allowed"],
            false
        );
    }
    #[test]
    fn pending_cancellations_and_pagination_do_not_truncate_recovery() {
        let mut source = Source::default();
        let mut runs = Vec::new();
        for id in (400..500).rev() {
            runs.push(run(id, now() - Duration::hours(1)));
            source.api.insert(
                format!("{PREFIX}runs/{id}/artifacts?per_page=100"),
                json!({"artifacts":[]}),
            );
            source.api.insert(
                format!("{PREFIX}runs/{id}/attempts/1/jobs?per_page=100"),
                json!({"total_count":0,"jobs":[]}),
            );
        }
        listing(&mut source, 1, runs);
        let boundary = failed(&mut source, 399, now() - Duration::hours(25));
        listing(&mut source, 2, vec![boundary]);
        assert!(load(&mut source, REPO, 500, 1, now()).unwrap()["reconciliation"].is_object());
    }
}
