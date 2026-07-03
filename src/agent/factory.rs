use crate::agent::AgentPrompts;
use crate::config::Config;
use crate::error::{AgentError, Result};
use crate::searxng::SearxngSession;
use crate::tools;
use crate::ResearchAgent;
use rig::client::CompletionClient;
use rig::providers::openai;

pub async fn build_agent(
    config: &Config,
    searxng_verbose: bool,
) -> Result<(
    ResearchAgent<openai::completion::CompletionModel>,
    &'static str,
    Option<SearxngSession>,
)> {
    let client = openai::Client::builder()
        .base_url(&config.openai_base_url)
        .api_key(&config.openai_api_key)
        .build()
        .map_err(|e| AgentError::Config(format!("failed to build OpenAI client: {e}")))?;

    let completions = client.completions_api();
    let model = completions.completion_model(&config.openai_model);
    let (toolset, search_provider, searxng_session) =
        tools::build_toolset(config, searxng_verbose).await?;

    let (_, max_searches) = config.search.limits_for_label(search_provider);
    let prompts = AgentPrompts::load(&config.config_dir(), config, search_provider)?;

    let mut agent =
        ResearchAgent::with_prompts(model, toolset, config.max_tool_calls, prompts);
    agent.set_tool_limits(max_searches, config.max_url_reads);

    Ok((agent, search_provider, searxng_session))
}
