use crate::error::{AgentError, Result};
use async_trait::async_trait;
use rig::completion::ToolDefinition;
use rig::tool::Tool;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SearchHit {
    pub title: String,
    pub url: String,
    pub snippet: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchResponse {
    pub hits: Vec<SearchHit>,
    /// Unix timestamp (seconds) when a cached entry expires, if served from cache.
    pub cached_until: Option<u64>,
}

#[async_trait]
pub trait SearchProvider: Send + Sync {
    async fn search(&self, query: &str, limit: usize) -> Result<SearchResponse>;
}

pub struct BraveSearch {
    api_key: String,
    client: reqwest::Client,
}

impl BraveSearch {
    pub fn new(api_key: String) -> Self {
        Self {
            api_key,
            client: reqwest::Client::new(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct BraveResponse {
    web: Option<BraveWeb>,
}

#[derive(Debug, Deserialize)]
struct BraveWeb {
    results: Option<Vec<BraveResult>>,
}

#[derive(Debug, Deserialize)]
struct BraveResult {
    title: Option<String>,
    url: Option<String>,
    description: Option<String>,
}

#[async_trait]
impl SearchProvider for BraveSearch {
    async fn search(&self, query: &str, limit: usize) -> Result<SearchResponse> {
        let response = self
            .client
            .get("https://api.search.brave.com/res/v1/web/search")
            .header("X-Subscription-Token", &self.api_key)
            .header("Accept", "application/json")
            .query(&[("q", query), ("count", &limit.to_string())])
            .send()
            .await?
            .error_for_status()
            .map_err(|e| AgentError::Search(e.to_string()))?
            .json::<BraveResponse>()
            .await?;

        let hits = response
            .web
            .and_then(|web| web.results)
            .unwrap_or_default()
            .into_iter()
            .take(limit)
            .map(|result| SearchHit {
                title: result.title.unwrap_or_default(),
                url: result.url.unwrap_or_default(),
                snippet: result.description.unwrap_or_default(),
            })
            .filter(|hit| !hit.url.is_empty())
            .collect();

        Ok(SearchResponse {
            hits,
            cached_until: None,
        })
    }
}

pub struct SerpApiSearch {
    api_key: String,
    client: reqwest::Client,
}

impl SerpApiSearch {
    pub fn new(api_key: String) -> Self {
        Self {
            api_key,
            client: reqwest::Client::new(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct SerpApiResponse {
    organic_results: Option<Vec<SerpApiResult>>,
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SerpApiResult {
    title: Option<String>,
    link: Option<String>,
    snippet: Option<String>,
}

#[async_trait]
impl SearchProvider for SerpApiSearch {
    async fn search(&self, query: &str, limit: usize) -> Result<SearchResponse> {
        let response = self
            .client
            .get("https://serpapi.com/search.json")
            .query(&[
                ("engine", "google"),
                ("q", query),
                ("num", &limit.to_string()),
                ("api_key", &self.api_key),
            ])
            .send()
            .await?
            .error_for_status()
            .map_err(|e| AgentError::Search(e.to_string()))?
            .json::<SerpApiResponse>()
            .await?;

        if let Some(error) = response.error {
            return Err(AgentError::Search(error));
        }

        let hits = response
            .organic_results
            .unwrap_or_default()
            .into_iter()
            .take(limit)
            .map(|result| SearchHit {
                title: result.title.unwrap_or_default(),
                url: result.link.unwrap_or_default(),
                snippet: result.snippet.unwrap_or_default(),
            })
            .filter(|hit| !hit.url.is_empty())
            .collect();

        Ok(SearchResponse {
            hits,
            cached_until: None,
        })
    }
}

pub struct SerperSearch {
    service: serper_sdk::SearchService,
}

impl SerperSearch {
    pub fn new(api_key: String) -> Self {
        Self {
            service: serper_sdk::SearchService::new(api_key)
                .expect("failed to create Serper search service"),
        }
    }
}

#[async_trait]
impl SearchProvider for SerperSearch {
    async fn search(&self, query: &str, limit: usize) -> Result<SearchResponse> {
        let search_query = serper_sdk::SearchQuery::new(query.to_string())
            .map_err(|e| AgentError::Search(e.to_string()))?;

        let response = self
            .service
            .search(&search_query)
            .await
            .map_err(|e| AgentError::Search(e.to_string()))?;

        let hits = response
            .organic_results()
            .iter()
            .take(limit)
            .map(|result| SearchHit {
                title: result.title.clone(),
                url: result.link.clone(),
                snippet: result.snippet.clone().unwrap_or_default(),
            })
            .filter(|hit| !hit.url.is_empty())
            .collect();

        Ok(SearchResponse {
            hits,
            cached_until: None,
        })
    }
}

#[derive(Debug, thiserror::Error)]
#[error("web search failed: {0}")]
pub struct WebSearchToolError(String);

#[derive(Clone)]
pub struct WebSearchTool {
    provider: std::sync::Arc<dyn SearchProvider>,
    /// Both the default and the hard cap for results per query, sourced from
    /// `search.<provider>.max_search_results`.
    max_results: usize,
}

impl WebSearchTool {
    pub fn new(provider: std::sync::Arc<dyn SearchProvider>, max_results: usize) -> Self {
        Self {
            provider,
            max_results: max_results.max(1),
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct WebSearchArgs {
    pub query: String,
    /// When omitted, defaults to the provider's configured `max_search_results`.
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WebSearchOutput {
    pub results: Vec<SearchHit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cached_until: Option<String>,
}

impl Tool for WebSearchTool {
    const NAME: &'static str = "web_search";

    type Error = WebSearchToolError;
    type Args = WebSearchArgs;
    type Output = WebSearchOutput;

    async fn definition(&self, _prompt: String) -> ToolDefinition {
        let max = self.max_results;
        ToolDefinition {
            name: Self::NAME.to_string(),
            description: "Search the web for current information on a topic.".to_string(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Search query"
                    },
                    "limit": {
                        "type": "integer",
                        "description": format!(
                            "Maximum number of results (default and max {max})"
                        ),
                        "minimum": 1,
                        "maximum": max
                    }
                },
                "required": ["query"]
            }),
        }
    }

    async fn call(&self, args: Self::Args) -> std::result::Result<Self::Output, Self::Error> {
        let limit = args.limit.unwrap_or(self.max_results).clamp(1, self.max_results);
        let response = self
            .provider
            .search(&args.query, limit)
            .await
            .map_err(|e| WebSearchToolError(e.to_string()))?;

        let cached_until = response
            .cached_until
            .map(crate::cache::format_cached_until);

        Ok(WebSearchOutput {
            results: response.hits,
            cached_until,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_serpapi_response() {
        let json = r#"{
            "organic_results": [
                {
                    "title": "Example",
                    "link": "https://example.com",
                    "snippet": "An example site"
                }
            ]
        }"#;

        let parsed: SerpApiResponse = serde_json::from_str(json).unwrap();
        let result = parsed.organic_results.unwrap().pop().unwrap();
        assert_eq!(result.title.as_deref(), Some("Example"));
        assert_eq!(result.link.as_deref(), Some("https://example.com"));
    }

    #[test]
    fn parses_brave_response() {
        let json = r#"{
            "web": {
                "results": [
                    {
                        "title": "Example",
                        "url": "https://example.com",
                        "description": "An example site"
                    }
                ]
            }
        }"#;

        let parsed: BraveResponse = serde_json::from_str(json).unwrap();
        let result = parsed.web.unwrap().results.unwrap().pop().unwrap();
        assert_eq!(result.title.as_deref(), Some("Example"));
        assert_eq!(result.url.as_deref(), Some("https://example.com"));
    }
}
