//! Fixed execution policy for the small, network-isolated display caretaker.
use crate::{Result, require};

const INSTRUCTIONS: &str = "Work from the host's preserved public observation and the registered local repository paths. Tool commands have no outbound network access: do not run curl, wget, gh or other remote lookups. Missing run logs or uncertain remote outcomes are missing evidence, not permission to infer a code defect. Start with the exact failed probe, job and step. Use rg with filenames and bounded matches, then read at most 80 relevant lines per command. Never dump whole source files, repository trees, generated output, dependency directories or logs. Tool output retained in model context is capped at 1024 tokens, so narrow a truncated query instead of repeating it. Keep this a small repair; do not start agents, install dependencies or launch broad builds. The trusted host runs registered validation after a patch. If the evidence shows only a transient provider failure, a protected concurrent update or an unavailable prerequisite, return no_fix with that exact evidence; do not invent a source change. The host's existing request, byte, output and time budgets remain authoritative.";

pub fn model_config(model: &str, base: &str) -> Result<String> {
    require(model == "gpt-6.1-sol", "unexpected monitor model")?;
    let port = base
        .strip_prefix("http://127.0.0.1:")
        .ok_or("model execution requires the local bounded gateway")?;
    require(
        !port.is_empty()
            && port.bytes().all(|b| b.is_ascii_digit())
            && port.parse::<u16>().is_ok_and(|p| p > 0),
        "invalid local gateway port",
    )?;
    Ok(format!(
        "approval_policy = \"never\"\nmodel_provider = \"nyxid\"\n\
         model = {}\nmodel_reasoning_effort = \"low\"\n\
         tool_output_token_limit = 1024\ndeveloper_instructions = {}\n\
         [features]\nmulti_agent = false\n\
         [model_providers.nyxid]\nname = \"nyxid\"\nwire_api = \"responses\"\n\
         base_url = {}\nenv_key = \"MONITOR_LOCAL_TOKEN\"\n\
         request_max_retries = 0\nstream_max_retries = 0\n\
         [sandbox_workspace_write]\nexclude_slash_tmp = true\nexclude_tmpdir_env_var = true\n",
        serde_json::to_string(model)?,
        serde_json::to_string(INSTRUCTIONS)?,
        serde_json::to_string(base)?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_registered_model_and_loopback_budget_gateway_can_be_configured() {
        for route in [
            "https://api.nyxid.ai/api/v1/proxy/s/chrono-llm",
            "http://127.0.0.1:0",
            "http://127.0.0.1:65536",
            "http://127.0.0.1:1234/extra",
            "http://127.0.0.1:1234\nkey=\"injected\"",
            "http://localhost:1234",
        ] {
            assert!(model_config("gpt-6.1-sol", route).is_err(), "{route}");
        }
        assert!(model_config("other-model", "http://127.0.0.1:1234").is_err());
        let config = model_config("gpt-6.1-sol", "http://127.0.0.1:1234").unwrap();
        assert!(config.contains("tool_output_token_limit = 1024\n"));
        assert!(config.contains("request_max_retries = 0\nstream_max_retries = 0"));
        assert!(config.contains("env_key = \"MONITOR_LOCAL_TOKEN\""));
        assert!(!config.contains("NYXID_API_KEY"));
    }
}
