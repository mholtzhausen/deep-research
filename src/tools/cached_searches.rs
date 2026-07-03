use crate::cache::SearchCache;
use rig::completion::ToolDefinition;
use rig::tool::Tool;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

const MIN_KEYWORDS: usize = 1;
const MAX_KEYWORDS: usize = 5;

#[derive(Debug, thiserror::Error)]
#[error("cached search lookup failed: {0}")]
pub struct CachedSearchesToolError(String);

#[derive(Clone)]
pub struct CachedSearchesTool {
    cache: Arc<SearchCache>,
}

impl CachedSearchesTool {
    pub fn new(cache: Arc<SearchCache>) -> Self {
        Self { cache }
    }
}

#[derive(Debug, Deserialize)]
pub struct CachedSearchesArgs {
    pub keywords: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CachedSearchesOutput {
    pub urls: Vec<String>,
}

impl Tool for CachedSearchesTool {
    const NAME: &'static str = "cached_searches";

    type Error = CachedSearchesToolError;
    type Args = CachedSearchesArgs;
    type Output = CachedSearchesOutput;

    async fn definition(&self, _prompt: String) -> ToolDefinition {
        ToolDefinition {
            name: Self::NAME.to_string(),
            description: "Look up URLs from previously cached web searches. Each keyword is matched \
                case-insensitively against stored search queries (substring match). Use when your \
                own web_search queries proved ineffective or lacking — this may surface URLs from \
                earlier related searches without another live search."
                .to_string(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "keywords": {
                        "type": "array",
                        "description": "Keywords to match against cached search queries",
                        "items": {
                            "type": "string"
                        },
                        "minItems": MIN_KEYWORDS,
                        "maxItems": MAX_KEYWORDS
                    }
                },
                "required": ["keywords"]
            }),
        }
    }

    async fn call(&self, args: Self::Args) -> std::result::Result<Self::Output, Self::Error> {
        let keywords: Vec<String> = args
            .keywords
            .into_iter()
            .map(|keyword| keyword.trim().to_string())
            .filter(|keyword| !keyword.is_empty())
            .collect();

        if keywords.len() < MIN_KEYWORDS {
            return Err(CachedSearchesToolError(format!(
                "provide at least {MIN_KEYWORDS} non-empty keyword"
            )));
        }
        if keywords.len() > MAX_KEYWORDS {
            return Err(CachedSearchesToolError(format!(
                "at most {MAX_KEYWORDS} keywords allowed"
            )));
        }

        let keyword_refs: Vec<&str> = keywords.iter().map(String::as_str).collect();
        let urls = self.cache.find_urls_by_keywords(&keyword_refs);

        Ok(CachedSearchesOutput { urls })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::SearchHit;
    use std::time::Duration;
    use tempfile::TempDir;

    #[tokio::test]
    async fn returns_urls_from_matching_cached_queries() {
        let dir = TempDir::new().unwrap();
        let cache = Arc::new(SearchCache::open(&dir.path().join("search.db")).unwrap());
        let hits = vec![
            SearchHit {
                title: "Rust async".into(),
                url: "https://example.com/async".into(),
                snippet: "async rust".into(),
            },
            SearchHit {
                title: "Other".into(),
                url: "https://example.com/other".into(),
                snippet: "other".into(),
            },
        ];
        cache.put(
            "serp:rust async:5",
            "serp",
            "rust async",
            5,
            &hits,
            Duration::from_secs(3600),
        );
        cache.put(
            "serp:python typing:5",
            "serp",
            "python typing",
            5,
            &[SearchHit {
                title: "Typing".into(),
                url: "https://example.com/python".into(),
                snippet: "typing".into(),
            }],
            Duration::from_secs(3600),
        );

        let tool = CachedSearchesTool::new(cache);
        let output = tool
            .call(CachedSearchesArgs {
                keywords: vec!["async".into()],
            })
            .await
            .unwrap();

        assert_eq!(
            output.urls,
            vec![
                "https://example.com/async".to_string(),
                "https://example.com/other".to_string(),
            ]
        );
    }

    #[tokio::test]
    async fn rejects_empty_keywords() {
        let dir = TempDir::new().unwrap();
        let cache = Arc::new(SearchCache::open(&dir.path().join("search.db")).unwrap());
        let tool = CachedSearchesTool::new(cache);

        let err = tool
            .call(CachedSearchesArgs {
                keywords: vec!["  ".into()],
            })
            .await
            .unwrap_err();
        assert!(err.to_string().contains("at least 1"));
    }

    #[tokio::test]
    async fn rejects_too_many_keywords() {
        let dir = TempDir::new().unwrap();
        let cache = Arc::new(SearchCache::open(&dir.path().join("search.db")).unwrap());
        let tool = CachedSearchesTool::new(cache);

        let err = tool
            .call(CachedSearchesArgs {
                keywords: vec![
                    "a".into(),
                    "b".into(),
                    "c".into(),
                    "d".into(),
                    "e".into(),
                    "f".into(),
                ],
            })
            .await
            .unwrap_err();
        assert!(err.to_string().contains("at most 5"));
    }
}
