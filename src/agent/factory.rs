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

    Ok((
        ResearchAgent::new(model, toolset, config.max_tool_calls),
        search_provider,
        searxng_session,
    ))
}
