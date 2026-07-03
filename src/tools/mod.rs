mod fetch;
mod search;

pub use fetch::FetchUrlTool;
pub use fetch::{FetchUrlArgs, FetchUrlOutput};
pub use search::{
    BraveSearch, SearchHit, SearchProvider, SearchResponse, SerpApiSearch, SerperSearch,
    WebSearchOutput, WebSearchTool,
};

use crate::cache::{CachingSearchProvider, SearchCache};
use crate::config::{Config, SearchProviderKind};
use crate::error::{AgentError, Result};
use crate::searxng::{build_searxng_provider, try_start_session, SearxngSession};
use rig::tool::ToolSet;
use std::sync::Arc;

pub async fn build_toolset(
    config: &Config,
    searxng_verbose: bool,
) -> Result<(ToolSet, &'static str, Option<SearxngSession>)> {
    let (inner, provider_label, searxng_session) =
        resolve_search_provider(config, searxng_verbose).await?;

    let search: Arc<dyn SearchProvider> = if config.search_cache.enabled {
        let cache = Arc::new(SearchCache::open_at_config_dir(&config.config_dir())?);
        Arc::new(CachingSearchProvider::new(
            inner,
            cache,
            config.search_cache.clone(),
            provider_label,
        ))
    } else {
        inner
    };

    Ok((
        ToolSet::builder()
            .static_tool(WebSearchTool::new(search))
            .static_tool(FetchUrlTool::new(
                config.fetch_timeout,
                config.fetch_max_bytes,
            ))
            .build(),
        provider_label,
        searxng_session,
    ))
}

async fn resolve_search_provider(
    config: &Config,
    searxng_verbose: bool,
) -> Result<(Arc<dyn SearchProvider>, &'static str, Option<SearxngSession>)> {
    if let Some(session) =
        try_start_session(&config.config_dir(), &config.searxng, searxng_verbose).await?
    {
        return Ok((
            build_searxng_provider(&session.endpoint, &config.searxng),
            "searxng",
            Some(session),
        ));
    }

    if config.searxng.prefer_searxng && !config.search_fallback_available() {
        return Err(AgentError::Config(
            "searxng is unavailable and no fallback search provider is configured; \
             set search API keys, fix the searxng directory permissions \
             (sudo rm -rf ~/.config/deep-research/searxng), or set searxng.prefer_searxng: false"
                .into(),
        ));
    }

    if config.searxng.prefer_searxng && searxng_verbose {
        eprintln!(
            "Note: SearXNG unavailable — using {} search fallback",
            config.search_provider.display_name()
        );
    }

    let (provider, label) = build_configured_provider(config)?;
    Ok((provider, label, None))
}

fn build_configured_provider(config: &Config) -> Result<(Arc<dyn SearchProvider>, &'static str)> {
    let provider = match config.search_provider {
        SearchProviderKind::Brave => Arc::new(BraveSearch::new(
            config
                .brave_api_key
                .clone()
                .ok_or_else(|| AgentError::Config("search.brave_api_key is required".into()))?,
        )) as Arc<dyn SearchProvider>,
        SearchProviderKind::Serp => Arc::new(SerpApiSearch::new(
            config
                .serp_api_key
                .clone()
                .ok_or_else(|| AgentError::Config("search.serp_api_key is required".into()))?,
        )) as Arc<dyn SearchProvider>,
        SearchProviderKind::Serper => Arc::new(SerperSearch::new(
            config
                .serper_api_key
                .clone()
                .ok_or_else(|| AgentError::Config("search.serper_api_key is required".into()))?,
        )) as Arc<dyn SearchProvider>,
    };

    Ok((provider, config.search_provider.as_str()))
}
