mod fetch;
mod search;

pub use fetch::FetchUrlTool;
pub use fetch::{FetchUrlArgs, FetchUrlOutput};
pub use search::{BraveSearch, SearchHit, SearchProvider, SearchResponse, SerpApiSearch, SerperSearch, WebSearchOutput, WebSearchTool};

use crate::cache::{CachingSearchProvider, SearchCache};
use crate::config::Config;
use crate::error::{AgentError, Result};
use rig::tool::ToolSet;
use std::sync::Arc;

pub fn build_toolset(config: &Config) -> Result<ToolSet> {
    let inner: Arc<dyn SearchProvider> = match config.search_provider {
        crate::config::SearchProviderKind::Brave => Arc::new(BraveSearch::new(
            config
                .brave_api_key
                .clone()
                .ok_or_else(|| AgentError::Config("BRAVE_API_KEY missing".into()))?,
        )),
        crate::config::SearchProviderKind::Serp => Arc::new(SerpApiSearch::new(
            config
                .serp_api_key
                .clone()
                .ok_or_else(|| AgentError::Config("SERP_API_KEY missing".into()))?,
        )),
        crate::config::SearchProviderKind::Serper => Arc::new(SerperSearch::new(
            config
                .serper_api_key
                .clone()
                .ok_or_else(|| AgentError::Config("SERPER_API_KEY missing".into()))?,
        )),
    };

    let search: Arc<dyn SearchProvider> = if config.search_cache.enabled {
        let cache = Arc::new(SearchCache::open_at_config_dir(&config.config_dir())?);
        Arc::new(CachingSearchProvider::new(
            inner,
            cache,
            config.search_cache.clone(),
            config.search_provider.as_str(),
        ))
    } else {
        inner
    };

    Ok(ToolSet::builder()
        .static_tool(WebSearchTool::new(search))
        .static_tool(FetchUrlTool::new(
            config.fetch_timeout,
            config.fetch_max_bytes,
        ))
        .build())
}
