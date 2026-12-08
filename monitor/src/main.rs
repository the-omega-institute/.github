use chrono::Utc;
use clap::Parser;
use display_monitor::{CAP, Read, Response, Result, inspect, require, reserve};
use serde_json::Value;
use std::{
    fs,
    io::{Cursor, Read as IoRead},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
#[derive(Parser)]
struct Cli {
    #[arg(long)]
    config: PathBuf,
    #[arg(long)]
    browser_results: PathBuf,
    #[arg(long)]
    output: PathBuf,
}
struct Http(reqwest::blocking::Client);
impl Read for Http {
    fn get(&mut self, url: &str) -> Result<Response> {
        require(url.starts_with("https://"), "public input requires HTTPS")?;
        let response = self.0.get(url).send()?;
        require(
            response.status().is_success(),
            &format!("public GET returned HTTP {}", response.status().as_u16()),
        )?;
        require(response.url().scheme() == "https", "non-HTTPS redirect")?;
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_owned();
        let mut bytes = Vec::new();
        response.take(CAP as u64 + 1).read_to_end(&mut bytes)?;
        require(bytes.len() <= CAP, "public input exceeds bound")?;
        Ok(Response {
            bytes,
            content_type,
        })
    }
}
fn gh(path: &str) -> Result<Vec<u8>> {
    // Only trusted public repository paths constructed by this program reach gh.
    let out = Command::new("gh").args(["api", path]).output()?;
    require(
        out.status.success(),
        "GitHub read unavailable; model history stays closed",
    )?;
    require(out.stdout.len() <= CAP, "GitHub read exceeds bound")?;
    Ok(out.stdout)
}
fn api(path: &str) -> Result<Value> {
    Ok(serde_json::from_slice(&gh(path)?)?)
}
fn observation(artifact: u64) -> Result<Value> {
    let raw = gh(&format!(
        "repos/{}/actions/artifacts/{artifact}/zip",
        std::env::var("GITHUB_REPOSITORY")?
    ))?;
    let mut archive = zip::ZipArchive::new(Cursor::new(raw))?;
    let names: Vec<String> = archive
        .file_names()
        .filter(|n| n.ends_with("observation.json"))
        .map(str::to_owned)
        .collect();
    require(names.len() == 1, "ambiguous observation artifact")?;
    let entry = archive.by_name(&names[0])?;
    require(entry.size() <= CAP as u64, "observation exceeds bound")?;
    let mut data = Vec::new();
    entry.take(CAP as u64 + 1).read_to_end(&mut data)?;
    require(data.len() <= CAP, "observation exceeds bound")?;
    Ok(serde_json::from_slice(&data)?)
}
struct GitHubHistory;
impl display_monitor::history::HistoryRead for GitHubHistory {
    fn api(&mut self, path: &str) -> Result<Value> {
        api(path)
    }
    fn observation(&mut self, artifact: u64) -> Result<Value> {
        observation(artifact)
    }
}
fn history(repo: &str, run: &str, attempt: u64) -> Result<Value> {
    display_monitor::history::load(&mut GitHubHistory, repo, run.parse()?, attempt, Utc::now())
}
fn output(name: &str, value: &str) -> Result<()> {
    if let Ok(path) = std::env::var("GITHUB_OUTPUT") {
        use std::io::Write;
        require(!value.contains(['\n', '\r']), "multiline output")?;
        writeln!(
            fs::OpenOptions::new().append(true).open(path)?,
            "{name}={value}"
        )?;
    }
    Ok(())
}
fn json_file(path: &Path) -> Result<Value> {
    let b = fs::read(path)?;
    require(b.len() <= CAP, "input exceeds bound")?;
    Ok(serde_json::from_slice(&b)?)
}
fn run() -> Result<()> {
    let cli = Cli::parse();
    let config = json_file(&cli.config)?;
    let browser = json_file(&cli.browser_results)?;
    let mut http = Http(
        reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(20))
            .user_agent("mathesis-paper-factory-verification")
            .default_headers({
                let mut h = reqwest::header::HeaderMap::new();
                h.insert(
                    reqwest::header::ACCEPT,
                    "application/json,text/html,*/*".parse()?,
                );
                h
            })
            .build()?,
    );
    let now = Utc::now();
    let mut observed = inspect(&config, &browser, &mut http, now)?;
    // Read fixed public job handles before sandboxing. A sandboxed repair has
    // no network authority and must not be asked to fetch its own evidence.
    for row in observed["observations"]
        .as_array_mut()
        .ok_or("observation rows missing")?
    {
        let Some(owner) = row["owner"].as_str().map(str::to_owned) else {
            continue;
        };
        if let Some(jobs) = row["evidence"]["failed_jobs"].as_array_mut() {
            for job in jobs.iter_mut().take(3) {
                let Some(id) = job["id"].as_u64() else {
                    continue;
                };
                match gh(&format!("repos/{owner}/actions/jobs/{id}/logs")) {
                    Ok(raw) => {
                        let text = String::from_utf8_lossy(&raw);
                        let lines: Vec<&str> = text
                            .lines()
                            .filter(|line| {
                                let lower = line.to_lowercase();
                                (lower.contains("error")
                                    || lower.contains("failed")
                                    || lower.contains("exception")
                                    || lower.contains("timed out"))
                                    && ![
                                        "token",
                                        "secret",
                                        "authorization",
                                        "api_key",
                                        "password",
                                        "nyxid_ag_",
                                        "ghp_",
                                        "github_pat_",
                                    ]
                                    .iter()
                                    .any(|s| lower.contains(s))
                            })
                            .collect();
                        job["failure_excerpt"] = lines
                            .into_iter()
                            .rev()
                            .take(12)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .map(|s| s.chars().take(300).collect::<String>())
                            .collect::<Vec<_>>()
                            .join("\n")
                            .into();
                    }
                    Err(_) => {
                        job["log_readback"] =
                            "unavailable; run and failed-step metadata retained".into()
                    }
                }
            }
        }
    }
    let repo = config["repository"].as_str().ok_or("repository missing")?;
    if let Ok(host) = std::env::var("GITHUB_REPOSITORY") {
        require(host == repo, "registration belongs to another repository")?;
    }
    if observed["state"] == "anomaly" {
        for target in config["targets"].as_object().unwrap().keys() {
            let pulls = api(&format!("repos/{target}/pulls?state=open&per_page=100"))?;
            let pulls = pulls.as_array().ok_or("invalid PR inventory")?;
            require(pulls.len() < 100, "PR coverage limit reached")?;
            let prefix = format!("monitor/{}-", repo.split('/').nth(1).ok_or("invalid repo")?);
            let marker = format!(
                "Incident: `{}`",
                observed["fingerprint"]
                    .as_str()
                    .ok_or("fingerprint missing")?
            );
            if let Some(pull) = pulls.iter().find(|p| {
                p["head"]["ref"]
                    .as_str()
                    .is_some_and(|s| s.starts_with(&prefix))
                    && p["body"].as_str().is_some_and(|s| s.contains(&marker))
            }) {
                observed["state"] = "waiting_pr".into();
                observed["repair_pr"] = pull["html_url"].clone();
                break;
            }
        }
    }
    if let Ok(run) = std::env::var("GITHUB_RUN_ID") {
        let attempt = std::env::var("GITHUB_RUN_ATTEMPT").unwrap_or_else(|_| "1".into());
        let requested = std::env::var("MONITOR_MODEL_ENABLED").as_deref() != Ok("false")
            && (observed["state"] == "anomaly"
                || std::env::var("MONITOR_VERIFY_MODEL").as_deref() == Ok("true")
                    && observed["state"] == "healthy");
        match history(repo, &run, attempt.parse()?).and_then(|history| {
            reserve(
                observed.clone(),
                Some(&history),
                &run,
                &attempt,
                requested,
                now,
            )
        }) {
            Ok(result) => observed = result,
            Err(error) => {
                observed["model_allowed"] = false.into();
                observed["model_budget_error"] = format!(
                    "prior reservation history unavailable; reconciliation required: {error}"
                )
                .chars()
                .take(300)
                .collect::<String>()
                .into();
            }
        }
    }
    if let Some(parent) = cli.output.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&cli.output, serde_json::to_vec_pretty(&observed)?)?;
    output("state", observed["state"].as_str().unwrap_or("unknown"))?;
    output(
        "fingerprint",
        observed["fingerprint"].as_str().unwrap_or(""),
    )?;
    output(
        "model_allowed",
        if observed["model_allowed"] == true {
            "true"
        } else {
            "false"
        },
    )?;
    Ok(())
}
fn main() {
    if let Err(error) = run() {
        eprintln!("display-monitor: {error}");
        std::process::exit(1);
    }
}
