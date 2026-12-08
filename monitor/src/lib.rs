//! Native public observation and bounded incident admission. No Python runtime.
pub mod execution;
pub mod history;
use chrono::{DateTime, Duration, Utc};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
pub const SCHEMA: &str = "omega.display-monitor.v1";
pub const CAP: usize = 8 * 1024 * 1024;
const DENIED: [&str; 2] = [
    "the-omega-institute/trureturing",
    "the-omega-institute/trureturing-requests",
];
pub fn require(ok: bool, message: &str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(message.to_owned().into())
    }
}
pub fn field<'a>(mut value: &'a Value, path: &str) -> Option<&'a Value> {
    for part in path.split('.') {
        value = if value.is_array() {
            value.get(part.parse::<usize>().ok()?)?
        } else {
            value.get(part)?
        };
    }
    Some(value)
}
pub fn validate(config: &Value) -> Result<()> {
    require(
        config["schema"] == SCHEMA,
        "unsupported monitor configuration",
    )?;
    let targets = config["targets"]
        .as_object()
        .ok_or("missing registered targets")?;
    require((1..=4).contains(&targets.len()), "expected 1..4 targets")?;
    let repository = config["repository"].as_str().ok_or("missing repository")?;
    require(
        targets.contains_key(repository),
        "own repository is not a repair target",
    )?;
    for (repo, target) in targets {
        require(
            !DENIED.contains(&repo.as_str()),
            "core research is outside monitor scope",
        )?;
        require(
            repo.split('/').count() == 2
                && repo
                    .split('/')
                    .all(|p| !p.is_empty() && p != "." && p != "..")
                && repo
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_/ .".contains(&b))
                && !repo.contains(' '),
            "invalid target repository",
        )?;
        require(
            target["auto_merge"] != true || repo == repository,
            "upstream PRs cannot auto-merge",
        )?;
        require(
            target["paths"].as_array().is_some_and(|x| !x.is_empty())
                && target["verify"].as_array().is_some_and(|x| !x.is_empty()),
            "missing repair scope or verification",
        )?;
        for path in target["paths"].as_array().unwrap() {
            let path = path.as_str().ok_or("invalid scope path")?;
            require(
                !path.starts_with('/')
                    && !path.starts_with(".git")
                    && !path.split('/').any(|p| p == ".."),
                "unsafe repair scope",
            )?;
        }
    }
    let checks = config["checks"].as_array().ok_or("missing probes")?;
    require((1..=12).contains(&checks.len()), "expected 1..12 probes")?;
    for check in checks {
        require(
            check["owner"]
                .as_str()
                .is_some_and(|r| targets.contains_key(r)),
            "unregistered probe owner",
        )?;
        require(
            matches!(check["kind"].as_str(), Some("json" | "html" | "materials")),
            "unsupported probe kind",
        )?;
    }
    Ok(())
}
pub struct Response {
    pub bytes: Vec<u8>,
    pub content_type: String,
}
pub trait Read {
    fn get(&mut self, url: &str) -> Result<Response>;
    fn json(&mut self, url: &str) -> Result<Value> {
        Ok(serde_json::from_slice(&self.get(url)?.bytes)?)
    }
}
fn check(
    check: &Value,
    response: &Response,
    now: DateTime<Utc>,
    reader: &mut impl Read,
) -> Result<()> {
    require(response.bytes.len() <= CAP, "public response exceeds 8 MiB")?;
    if check["kind"] == "html" {
        let text = String::from_utf8_lossy(&response.bytes).to_lowercase();
        require(
            response.content_type.contains("text/html") && text.contains("<html"),
            "expected HTML",
        )?;
        return require(
            text.contains(&check["contains"].as_str().unwrap_or("").to_lowercase()),
            "expected page content is absent",
        );
    }
    require(response.content_type.contains("json"), "expected JSON")?;
    let value: Value = serde_json::from_slice(&response.bytes)?;
    for (path, expected) in check["equals"].as_object().into_iter().flatten() {
        require(
            field(&value, path) == Some(expected),
            &format!("wrong public identity at {path}"),
        )?;
    }
    for path in check["required"].as_array().into_iter().flatten() {
        require(
            path.as_str()
                .and_then(|p| field(&value, p))
                .is_some_and(|v| !v.is_null()),
            "missing public field",
        )?;
    }
    if let Some(path) = check["nonempty"].as_str() {
        let v = field(&value, path).ok_or("missing public collection")?;
        require(
            match v {
                Value::Array(a) => !a.is_empty(),
                Value::Object(a) => !a.is_empty(),
                Value::String(s) => !s.is_empty(),
                _ => false,
            },
            "empty public collection",
        )?;
    }
    if let Some(limit) = check["max_age_seconds"].as_i64() {
        let raw = field(
            &value,
            check["timestamp"]
                .as_str()
                .ok_or("missing timestamp path")?,
        )
        .and_then(Value::as_str)
        .ok_or("missing observation time")?;
        let stamp = DateTime::parse_from_rfc3339(raw)?;
        let age = now.signed_duration_since(stamp).num_seconds();
        require(
            age >= -300 && age <= limit,
            "public observation is stale or in the future",
        )?;
    }
    if check["kind"] == "materials" {
        let rows = value["entries"]
            .as_array()
            .filter(|r| !r.is_empty())
            .ok_or("empty materials index")?;
        let size = rows.len().min(3);
        let offset = ((now.timestamp().max(0) as usize / 3600) * size) % rows.len();
        for n in 0..size {
            let row = &rows[(offset + n) % rows.len()];
            let repo = row["repository_url"]
                .as_str()
                .ok_or("missing material repository")?;
            require(
                repo.starts_with("https://github.com/mathesis-papers/"),
                "foreign material repository",
            )?;
            let site = format!(
                "https://papers.trureturing.org/{}/",
                repo.rsplit('/').next().unwrap_or("")
            );
            require(
                row["site_url"] == site && row["version"].as_u64().is_some(),
                "wrong material source binding",
            )?;
            let mut links: Vec<&str> = row["reading"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(_, v)| v.as_str())
                .collect();
            links.extend(
                row["visualizations"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v["url"].as_str()),
            );
            for link in links.into_iter().take(4) {
                require(
                    link.starts_with(&site) && !link.contains(".."),
                    "material URL escaped paper site",
                )?;
                let data = reader.get(link)?;
                require(
                    data.content_type.contains("text/html")
                        && String::from_utf8_lossy(&data.bytes)
                            .to_lowercase()
                            .contains("<html"),
                    "declared material unavailable",
                )?;
            }
        }
    }
    Ok(())
}
/// Fixed public workflow identifiers and failed-step metadata are collected
/// before entering the credential-free model sandbox. No arbitrary URL follows.
fn workflow_evidence(check: &Value, body: &Value, reader: &mut impl Read) -> Result<Value> {
    let url = check["url"].as_str().ok_or("probe URL missing")?;
    let owner = check["owner"].as_str().ok_or("owner missing")?;
    let prefix = format!("https://api.github.com/repos/{owner}/actions/workflows/");
    require(
        url.starts_with(&prefix),
        "probe is not a registered workflow source",
    )?;
    let run = body["workflow_runs"]
        .as_array()
        .and_then(|x| x.first())
        .ok_or("no completed workflow receipt")?;
    require(
        run["repository"]["full_name"]
            .as_str()
            .map(|s| s == owner)
            .unwrap_or(true),
        "foreign workflow receipt",
    )?;
    let id = run["id"].as_u64().ok_or("invalid workflow run id")?;
    let jobs = reader.json(&format!(
        "https://api.github.com/repos/{owner}/actions/runs/{id}/jobs?per_page=100"
    ))?;
    let failed:Vec<Value>=jobs["jobs"].as_array().ok_or("workflow jobs missing")?.iter()
        .filter(|j|j["conclusion"]!="success" && j["conclusion"]!="skipped")
        .take(12).map(|j|json!({"id":j["id"],"name":j["name"],"conclusion":j["conclusion"],
            "failed_steps":j["steps"].as_array().into_iter().flatten().filter(|s|s["conclusion"]=="failure").take(12).map(|s|json!({"name":s["name"],"number":s["number"]})).collect::<Vec<_>>()})).collect();
    Ok(
        json!({"run_id":id,"source_commit":run["head_sha"],"conclusion":run["conclusion"],"path":run["path"],"url":format!("https://github.com/{owner}/actions/runs/{id}"),"failed_jobs":failed}),
    )
}
pub fn inspect(
    config: &Value,
    browser: &Value,
    reader: &mut impl Read,
    now: DateTime<Utc>,
) -> Result<Value> {
    validate(config)?;
    let mut rows = Vec::new();
    let mut failed = Vec::new();
    for check_config in config["checks"].as_array().unwrap() {
        let url = check_config["url"].as_str().ok_or("probe URL missing")?;
        let mut row = json!({"id":check_config["id"],"url":url,"owner":check_config["owner"]});
        let response = reader.get(url);
        let outcome = response
            .as_ref()
            .map_err(|e| e.to_string())
            .and_then(|r| check(check_config, r, now, reader).map_err(|e| e.to_string()));
        match outcome {
            Ok(()) => {
                row["state"] = "healthy".into();
                row["sha256"] =
                    format!("{:x}", Sha256::digest(&response.as_ref().unwrap().bytes)).into();
            }
            Err(error) => {
                row["state"] = "failed".into();
                row["reason"] = error.chars().take(500).collect::<String>().into();
                if url.starts_with("https://api.github.com/")
                    && url.contains("/actions/workflows/")
                    && let Ok(body) = response
                        .as_ref()
                        .map_err(|_| ())
                        .and_then(|r| serde_json::from_slice::<Value>(&r.bytes).map_err(|_| ()))
                {
                    match workflow_evidence(check_config, &body, reader) {
                        Ok(e) => row["evidence"] = e,
                        Err(_) => {
                            row["evidence_error"] = "completed workflow details unavailable".into()
                        }
                    }
                }
                failed.push(
                    check_config["id"]
                        .as_str()
                        .ok_or("probe id missing")?
                        .to_owned(),
                );
            }
        }
        rows.push(row);
    }
    let expected: BTreeSet<&str> = config["browser"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c["id"].as_str())
        .collect();
    let observed = browser
        .as_array()
        .ok_or("browser results must be an array")?;
    let mut seen = BTreeSet::new();
    for row in observed {
        let id = row["id"].as_str().ok_or("browser id missing")?;
        require(
            expected.contains(id) && seen.insert(id),
            "foreign or duplicate browser observation",
        )?;
        let registered = config["browser"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .unwrap();
        require(row["owner"] == registered["owner"], "foreign browser owner")?;
        if row["state"] != "healthy" {
            failed.push(id.to_owned());
        }
        rows.push(row.clone());
    }
    require(expected == seen, "registered browser observation missing")?;
    failed.sort();
    let quoted = failed
        .iter()
        .map(|s| serde_json::to_string(s).unwrap())
        .collect::<Vec<_>>()
        .join(", ");
    let identity = format!(
        "{{\"failed\": [{quoted}], \"repository\": {}}}",
        serde_json::to_string(&config["repository"])?
    );
    Ok(
        json!({"schema":SCHEMA,"repository":config["repository"],"observed_at":now.to_rfc3339(),"state":if failed.is_empty(){"healthy"}else{"anomaly"},
        "fingerprint":format!("{:x}",Sha256::digest(identity.as_bytes()))[..20],"observations":rows}),
    )
}
/// Keep spent reservations; a failed diagnosis may retry after 24 hours under
/// the original two-session daily cap. It cannot suppress repair for seven days.
pub fn reserve(
    mut observation: Value,
    previous: Option<&Value>,
    run: &str,
    attempt: &str,
    requested: bool,
    now: DateTime<Utc>,
) -> Result<Value> {
    let mut reservations = Vec::new();
    if let Some(previous) = previous {
        require(
            previous["schema"] == "display-monitor-budget.v1",
            "invalid model budget schema",
        )?;
        for row in previous["reservations"]
            .as_array()
            .ok_or("invalid reservation inventory")?
        {
            let stamp = DateTime::parse_from_rfc3339(
                row["at"].as_str().ok_or("missing reservation time")?,
            )?
            .with_timezone(&Utc);
            require(
                stamp <= now + Duration::minutes(5),
                "reservation time is in future",
            )?;
            if stamp >= now - Duration::days(31) {
                reservations.push(row.clone());
            }
        }
    }
    require(
        reservations.len() <= 64,
        "reservation history exceeds bound",
    )?;
    let incident = if observation["state"] == "anomaly" {
        observation["fingerprint"]
            .as_str()
            .ok_or("missing fingerprint")?
    } else {
        "manual-acceptance"
    }
    .to_owned();
    let today = reservations
        .iter()
        .filter(|r| {
            r["at"]
                .as_str()
                .is_some_and(|s| s.starts_with(&now.format("%Y-%m-%d").to_string()))
        })
        .count();
    let repeated = reservations.iter().any(|r| {
        r["incident"] == incident
            && DateTime::parse_from_rfc3339(r["at"].as_str().unwrap_or(""))
                .is_ok_and(|t| t.with_timezone(&Utc) > now - Duration::hours(24))
    });
    let (allowed, reason) = if !requested {
        (false, "healthy probes or caller setting require no model")
    } else if attempt != "1" {
        (false, "reruns cannot repeat paid model work")
    } else if previous.is_none() {
        (false, "model history unavailable; no model dispatched")
    } else if repeated {
        (false, "same incident reserved within the last 24 hours")
    } else if today >= 2 {
        (false, "two model sessions already reserved today")
    } else {
        (true, "bounded model session reserved before dispatch")
    };
    if allowed {
        reservations.push(
            json!({"run_id":run,"attempt":attempt,"incident":incident,"at":now.to_rfc3339()}),
        );
    }
    observation["model_budget"] =
        json!({"schema":"display-monitor-budget.v1","reservations":reservations});
    if let Some(reconciliation) = previous.and_then(|p| p.get("reconciliation")) {
        observation["model_budget"]["reconciliation"] = reconciliation.clone();
    }
    observation["model_allowed"] = allowed.into();
    observation["model_budget_reason"] = reason.into();
    observation["reservation_run_id"] = run.into();
    observation["reservation_attempt"] = attempt.into();
    Ok(observation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    struct Fake(BTreeMap<String, String>);
    impl Read for Fake {
        fn get(&mut self, url: &str) -> Result<Response> {
            Ok(Response {
                bytes: self
                    .0
                    .get(url)
                    .ok_or("missing fixture")?
                    .as_bytes()
                    .to_vec(),
                content_type: "application/json".into(),
            })
        }
    }
    fn now() -> DateTime<Utc> {
        "2026-12-01T00:00:00Z".parse().unwrap()
    }
    fn config() -> Value {
        json!({"schema":SCHEMA,"repository":"org/site","targets":{"org/site":{"paths":["site/"],"verify":[["test"]]}},"checks":[{"id":"publisher","kind":"json","owner":"org/site","url":"https://api.github.com/repos/org/site/actions/workflows/publish.yml/runs","equals":{"workflow_runs.0.conclusion":"success"}}],"browser":[]})
    }
    #[test]
    fn failed_publication_carries_exact_run_and_failed_step_into_sandbox() {
        let mut f=Fake(BTreeMap::from([("https://api.github.com/repos/org/site/actions/workflows/publish.yml/runs".into(),r#"{"workflow_runs":[{"id":42,"head_sha":"source","conclusion":"failure","path":"publish.yml"}]}"#.into()),("https://api.github.com/repos/org/site/actions/runs/42/jobs?per_page=100".into(),r#"{"jobs":[{"id":7,"name":"publish","conclusion":"failure","steps":[{"name":"Exact readback","number":9,"conclusion":"failure"}]}]}"#.into())]));
        let o = inspect(&config(), &json!([]), &mut f, now()).unwrap();
        assert_eq!(o["state"], "anomaly");
        assert_eq!(o["observations"][0]["evidence"]["run_id"], 42);
        assert_eq!(
            o["observations"][0]["evidence"]["failed_jobs"][0]["failed_steps"][0]["name"],
            "Exact readback"
        );
    }
    #[test]
    fn missing_browser_input_never_becomes_healthy() {
        let mut c = config();
        c["checks"][0] = json!({"id":"data","kind":"json","owner":"org/site","url":"data"});
        c["browser"] = json!([{"id":"reader","owner":"org/site"}]);
        assert!(
            inspect(
                &c,
                &json!([]),
                &mut Fake(BTreeMap::from([("data".into(), "{}".into())])),
                now()
            )
            .is_err()
        );
    }
    #[test]
    fn same_incident_can_resume_next_day_without_refunding_failed_reservation() {
        let old = json!({"schema":"display-monitor-budget.v1","reservations":[{"run_id":"1","attempt":"1","incident":"abc","at":"2026-11-29T00:00:00Z"}]});
        let o = reserve(
            json!({"state":"anomaly","fingerprint":"abc"}),
            Some(&old),
            "2",
            "1",
            true,
            now(),
        )
        .unwrap();
        assert_eq!(o["model_allowed"], true);
        assert_eq!(
            o["model_budget"]["reservations"].as_array().unwrap().len(),
            2
        );
        let repeated = reserve(o.clone(), Some(&o["model_budget"]), "3", "1", true, now()).unwrap();
        assert_eq!(repeated["model_allowed"], false);
    }
    #[test]
    fn daily_cap_and_attempt_identity_still_apply() {
        let old = json!({"schema":"display-monitor-budget.v1","reservations":[{"incident":"x","at":"2026-12-01T00:00:00Z"},{"incident":"y","at":"2026-12-01T00:00:00Z"}]});
        let o = json!({"state":"anomaly","fingerprint":"new"});
        assert_eq!(
            reserve(o.clone(), Some(&old), "3", "1", true, now()).unwrap()["model_allowed"],
            false
        );
        assert_eq!(
            reserve(
                o,
                Some(&json!({"schema":"display-monitor-budget.v1","reservations":[]})),
                "3",
                "2",
                true,
                now()
            )
            .unwrap()["model_allowed"],
            false
        );
    }
    #[test]
    fn core_targets_and_upstream_merge_are_rejected() {
        let mut c = config();
        c["targets"]["the-omega-institute/trureturing"] =
            json!({"paths":["x"],"verify":[["test"]]});
        assert!(validate(&c).is_err());
    }
}
