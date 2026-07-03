mod cached_searches;
mod fetch;
mod search;

pub use cached_searches::{CachedSearchesOutput, CachedSearchesTool};
pub use fetch::FetchUrlTool;
pub use fetch::{FetchUrlArgs, FetchUrlOutput};
pub use search::{
    BraveSearch, SearchHit, SearchProvider, SearchResponse, SerpApiSearch, SerperSearch,
    WebSearchOutput, WebSearchTool,
};

use crate::cache::{CachingSearchProvider, ContentCache, SearchCache, UrlErrorCache};
use crate::config::{Config, SearchProviderId};
use crate::error::{AgentError, Result};
use crate::searxng::{
    build_searxng_provider, connect_remote_host, try_start_docker_session, SearxngSession,
};
use rig::tool::ToolSet;
use std::sync::Arc;

/// A resolved search backend: the provider, its stable label, and (for local Docker SearXNG)
/// the session handle whose lifetime keeps the container alive.
type ResolvedProvider = (Arc<dyn SearchProvider>, &'static str, Option<SearxngSession>);

pub async fn build_toolset(
    config: &Config,
    searxng_verbose: bool,
) -> Result<(ToolSet, &'static str, Option<SearxngSession>)> {
    let (inner, provider_label, searxng_session) =
        resolve_search_provider(config, searxng_verbose).await?;

    let search_cache = Arc::new(SearchCache::open_at_config_dir(&config.config_dir())?);

    let search: Arc<dyn SearchProvider> = if config.search_cache.enabled {
        Arc::new(CachingSearchProvider::new(
            inner,
            Arc::clone(&search_cache),
            config.search_cache.clone(),
            provider_label,
        ))
    } else {
        inner
    };

    let (max_search_results, _) = config.search.limits_for_label(provider_label);

    let content_cache = if config.content_cache.enabled {
        Some(Arc::new(ContentCache::open_at_config_dir(&config.config_dir())?))
    } else {
        None
    };

    let url_error_cache = if config.url_error_cache.enabled || config.url_error_cache.domains.enabled
    {
        Some(Arc::new(UrlErrorCache::open_at_config_dir(&config.config_dir())?))
    } else {
        None
    };

    Ok((
        ToolSet::builder()
            .static_tool(WebSearchTool::new(search, max_search_results))
            .static_tool(CachedSearchesTool::new(search_cache))
            .static_tool(FetchUrlTool::new(
                config.fetch_timeout,
                config.fetch_max_bytes,
                config.content_cache.clone(),
                content_cache,
                config.url_error_cache.clone(),
                url_error_cache,
            ))
            .build(),
        provider_label,
        searxng_session,
    ))
}

async fn resolve_search_provider(config: &Config, verbose: bool) -> Result<ResolvedProvider> {
    let mut failures: Vec<String> = Vec::new();

    for &provider_id in &config.search.providers {
        match try_provider(config, provider_id, verbose).await {
            Ok(Some(result)) => return Ok(result),
            Ok(None) => {
                failures.push(format!("{}: not available", provider_id.display_name()));
            }
            Err(e) => {
                failures.push(format!("{}: {e}", provider_id.display_name()));
            }
        }
    }

    let detail = if failures.is_empty() {
        "no search providers configured".to_string()
    } else {
        failures.join("; ")
    };

    Err(AgentError::Config(format!(
        "no search provider available ({detail}); configure API keys, set search.searxng.host, \
         fix searxng directory permissions (sudo rm -rf ~/.config/deep-research/searxng), \
         or adjust search.providers"
    )))
}

async fn try_provider(
    config: &Config,
    provider_id: SearchProviderId,
    verbose: bool,
) -> Result<Option<ResolvedProvider>> {
    match provider_id {
        SearchProviderId::Searxng => try_searxng(config, verbose).await,
        SearchProviderId::Brave | SearchProviderId::Serp | SearchProviderId::Serper => {
            try_api_provider(config, provider_id, verbose)
        }
    }
}

async fn try_searxng(config: &Config, verbose: bool) -> Result<Option<ResolvedProvider>> {
    let searxng = &config.search.searxng;

    if let Some(host) = &searxng.host {
        match connect_remote_host(host, searxng, verbose).await {
            Ok(endpoint) => {
                if verbose {
                    eprintln!(
                        "Using remote SearXNG at {}/search?format={}",
                        endpoint.base_url,
                        searxng.format.as_str()
                    );
                }
                return Ok(Some((
                    build_searxng_provider(&endpoint, searxng),
                    "searxng",
                    None,
                )));
            }
            Err(e) => {
                if verbose {
                    eprintln!("Remote SearXNG unavailable: {e}");
                }
                return Ok(None);
            }
        }
    }

    if let Some(session) =
        try_start_docker_session(&config.config_dir(), searxng, verbose).await?
    {
        return Ok(Some((
            build_searxng_provider(&session.endpoint, searxng),
            "searxng",
            Some(session),
        )));
    }

    Ok(None)
}

fn try_api_provider(
    config: &Config,
    provider_id: SearchProviderId,
    verbose: bool,
) -> Result<Option<ResolvedProvider>> {
    let api = config.search.api_provider(provider_id);
    let Some(api_key) = api.api_key.clone() else {
        if verbose {
            eprintln!(
                "Skipping {} — no API key configured",
                provider_id.display_name()
            );
        }
        return Ok(None);
    };

    let provider: Arc<dyn SearchProvider> = match provider_id {
        SearchProviderId::Brave => Arc::new(BraveSearch::new(api_key)),
        SearchProviderId::Serp => Arc::new(SerpApiSearch::new(api_key)),
        SearchProviderId::Serper => Arc::new(SerperSearch::new(api_key)),
        SearchProviderId::Searxng => unreachable!(),
    };

    if verbose {
        eprintln!("Using {} search", provider_id.display_name());
    }

    Ok(Some((provider, provider_id.as_str(), None)))
}
