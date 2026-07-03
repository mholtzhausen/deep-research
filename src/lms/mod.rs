use crate::config::Config;
use crate::error::{AgentError, Result};
use serde::Deserialize;
use std::time::Duration;

/// Maximum time to wait for LM Studio to load a model. Local model loads can take several
/// minutes on first run or after a model swap.
const MODEL_LOAD_TIMEOUT: Duration = Duration::from_secs(30 * 60);

#[derive(Debug, Deserialize)]
struct LoadModelResponse {
    #[serde(default)]
    error: Option<String>,
}

/// Derive the LM Studio native `/api/v1/models/load` URL from an OpenAI-compatible `base_url`.
pub fn load_endpoint(openai_base_url: &str) -> Result<String> {
    let parsed = url::Url::parse(openai_base_url.trim_end_matches('/'))
        .map_err(|e| AgentError::Config(format!("invalid `openai.base_url`: {e}")))?;
    let origin = parsed.origin();
    if !origin.is_tuple() {
        return Err(AgentError::Config(format!(
            "could not resolve origin from `openai.base_url` `{}`",
            openai_base_url
        )));
    }
    Ok(format!(
        "{}/api/v1/models/load",
        origin.ascii_serialization()
    ))
}

pub async fn load_model(config: &Config) -> Result<()> {
    let endpoint = load_endpoint(&config.openai_base_url)?;
    let client = reqwest::Client::builder()
        .timeout(MODEL_LOAD_TIMEOUT)
        .build()
        .map_err(|e| AgentError::Http(e))?;

    let response = client
        .post(&endpoint)
        .json(&serde_json::json!({ "model": config.openai_model }))
        .send()
        .await?;

    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(AgentError::Config(format!(
            "LM Studio model load failed ({status}): {}",
            body.trim()
        )));
    }

    if let Ok(body) = response.json::<LoadModelResponse>().await {
        if let Some(error) = body.error.filter(|message| !message.trim().is_empty()) {
            return Err(AgentError::Config(format!(
                "LM Studio model load failed: {error}"
            )));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[test]
    fn load_endpoint_strips_v1_suffix() {
        assert_eq!(
            load_endpoint("http://localhost:1234/v1").unwrap(),
            "http://localhost:1234/api/v1/models/load"
        );
    }

    #[test]
    fn load_endpoint_handles_trailing_slash() {
        assert_eq!(
            load_endpoint("http://127.0.0.1:8080/v1/").unwrap(),
            "http://127.0.0.1:8080/api/v1/models/load"
        );
    }

    #[tokio::test]
    async fn load_model_posts_model_name() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v1/models/load"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({})))
            .mount(&server)
            .await;

        let config = Config {
            openai_base_url: format!("{}/v1", server.uri()),
            openai_api_key: String::new(),
            openai_model: "lmstudio-community/qwen2.5-7b-instruct".to_string(),
            openai_provider: crate::config::OpenAiProvider::Lms,
            persistence: crate::config::PersistenceConfig {
                enabled: false,
                path: None,
            },
            search: crate::config::SearchConfig {
                providers: vec![crate::config::SearchProviderId::Searxng],
                searxng: crate::config::SearxngProviderConfig {
                    host: None,
                    startup_timeout_secs: 30,
                    max_search_results: 10,
                    max_searches: 10,
                    format: crate::config::SearxngResponseFormat::Json,
                    delay: 1,
                },
                brave: crate::config::ApiProviderConfig {
                    api_key: None,
                    max_search_results: 10,
                    max_searches: 10,
                },
                serp: crate::config::ApiProviderConfig {
                    api_key: None,
                    max_search_results: 10,
                    max_searches: 10,
                },
                serper: crate::config::ApiProviderConfig {
                    api_key: None,
                    max_search_results: 10,
                    max_searches: 10,
                },
            },
            max_tool_calls: 20,
            max_url_reads: 20,
            fetch_timeout: Duration::from_secs(30),
            fetch_max_bytes: 2_000_000,
            search_cache: crate::cache::SearchCacheConfig {
                enabled: true,
                min_ttl: Duration::from_secs(900),
                max_ttl: Duration::from_secs(86_400),
            },
            content_cache: crate::cache::ContentCacheConfig {
                enabled: true,
                min_ttl: Duration::from_secs(3600),
                max_ttl: Duration::from_secs(604_800),
            },
            url_error_cache: crate::cache::UrlErrorCacheConfig {
                enabled: true,
                ttl: crate::cache::UrlErrorTtlConfig {
                    default_ttl: Duration::from_secs(3600),
                    by_code: std::collections::HashMap::new(),
                },
                domains: crate::cache::DomainBlacklistConfig {
                    enabled: true,
                    error_threshold: 3,
                    blacklist_ttl: Duration::from_secs(604_800),
                },
            },
            config_path: std::path::PathBuf::from("/tmp/config.yml"),
        };

        load_model(&config).await.unwrap();
    }
}
