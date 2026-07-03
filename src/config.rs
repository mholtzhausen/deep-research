use crate::error::{AgentError, Result};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchProviderKind {
    Brave,
    Serp,
    Serper,
}

impl SearchProviderKind {
    pub fn parse(value: &str) -> Result<Self> {
        match value.to_ascii_lowercase().as_str() {
            "brave" => Ok(Self::Brave),
            "serp" | "serpapi" | "serp-api" => Ok(Self::Serp),
            "serper" => Ok(Self::Serper),
            other => Err(AgentError::Config(format!(
                "invalid SEARCH_PROVIDER `{other}`; expected `brave`, `serp`, or `serper`"
            ))),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub openai_base_url: String,
    pub openai_api_key: String,
    pub openai_model: String,
    pub search_provider: SearchProviderKind,
    pub brave_api_key: Option<String>,
    pub serp_api_key: Option<String>,
    pub serper_api_key: Option<String>,
    pub max_tool_calls: usize,
    pub fetch_timeout: Duration,
    pub fetch_max_bytes: usize,
}

impl Config {
    pub fn from_env() -> Result<Self> {
        // Load `.env` if present; existing process env vars take precedence.
        let _ = dotenvy::dotenv();

        let openai_model = std::env::var("OPENAI_MODEL").map_err(|_| {
            AgentError::Config("OPENAI_MODEL is required".to_string())
        })?;

        let search_provider =
            SearchProviderKind::parse(&std::env::var("SEARCH_PROVIDER").unwrap_or_else(|_| {
                "serp".to_string()
            }))?;

        let brave_api_key = std::env::var("BRAVE_API_KEY").ok().filter(|k| !k.is_empty());
        let serp_api_key = std::env::var("SERP_API_KEY").ok().filter(|k| !k.is_empty());
        let serper_api_key = std::env::var("SERPER_API_KEY").ok().filter(|k| !k.is_empty());

        match search_provider {
            SearchProviderKind::Brave if brave_api_key.is_none() => {
                return Err(AgentError::Config(
                    "BRAVE_API_KEY is required when SEARCH_PROVIDER=brave".to_string(),
                ));
            }
            SearchProviderKind::Serp if serp_api_key.is_none() => {
                return Err(AgentError::Config(
                    "SERP_API_KEY is required when SEARCH_PROVIDER=serp".to_string(),
                ));
            }
            SearchProviderKind::Serper if serper_api_key.is_none() => {
                return Err(AgentError::Config(
                    "SERPER_API_KEY is required when SEARCH_PROVIDER=serper".to_string(),
                ));
            }
            _ => {}
        }

        let fetch_timeout_secs = std::env::var("FETCH_TIMEOUT_SECS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(30);

        let fetch_max_bytes = std::env::var("FETCH_MAX_BYTES")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(2_000_000);

        let max_tool_calls = std::env::var("MAX_TOOL_CALLS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(20);

        if max_tool_calls == 0 {
            return Err(AgentError::Config(
                "MAX_TOOL_CALLS must be greater than zero".to_string(),
            ));
        }

        Ok(Self {
            openai_base_url: std::env::var("OPENAI_BASE_URL")
                .unwrap_or_else(|_| "http://localhost:1234/v1".to_string()),
            openai_api_key: std::env::var("OPENAI_API_KEY").unwrap_or_default(),
            openai_model,
            search_provider,
            brave_api_key,
            serp_api_key,
            serper_api_key,
            max_tool_calls,
            fetch_timeout: Duration::from_secs(fetch_timeout_secs),
            fetch_max_bytes,
        })
    }

    pub fn with_overrides(
        mut self,
        model: Option<String>,
        max_tool_calls: Option<usize>,
        search_provider: Option<SearchProviderKind>,
    ) -> Result<Self> {
        if let Some(model) = model {
            self.openai_model = model;
        }

        if let Some(max_tool_calls) = max_tool_calls {
            if max_tool_calls == 0 {
                return Err(AgentError::Config(
                    "max_tool_calls must be greater than zero".to_string(),
                ));
            }
            self.max_tool_calls = max_tool_calls;
        }

        if let Some(search_provider) = search_provider {
            self.search_provider = search_provider;
            match search_provider {
                SearchProviderKind::Brave if self.brave_api_key.is_none() => {
                    return Err(AgentError::Config(
                        "BRAVE_API_KEY is required when using brave search".to_string(),
                    ));
                }
                SearchProviderKind::Serp if self.serp_api_key.is_none() => {
                    return Err(AgentError::Config(
                        "SERP_API_KEY is required when using serp search".to_string(),
                    ));
                }
                SearchProviderKind::Serper if self.serper_api_key.is_none() => {
                    return Err(AgentError::Config(
                        "SERPER_API_KEY is required when using serper search".to_string(),
                    ));
                }
                _ => {}
            }
        }

        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_search_provider() {
        assert_eq!(
            SearchProviderKind::parse("brave").unwrap(),
            SearchProviderKind::Brave
        );
        assert_eq!(
            SearchProviderKind::parse("serp").unwrap(),
            SearchProviderKind::Serp
        );
        assert_eq!(
            SearchProviderKind::parse("serpapi").unwrap(),
            SearchProviderKind::Serp
        );
        assert_eq!(
            SearchProviderKind::parse("SERPER").unwrap(),
            SearchProviderKind::Serper
        );
        assert!(SearchProviderKind::parse("bing").is_err());
    }
}
