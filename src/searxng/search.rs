use crate::error::{AgentError, Result};
use crate::tools::{SearchHit, SearchProvider, SearchResponse};
use async_trait::async_trait;
use serde::Deserialize;

/// Search query parameters derived from the deployed SearXNG `settings.yml`.
#[derive(Debug, Clone)]
pub struct SearxngQueryParams {
    pub language: String,
    pub safesearch: u8,
    pub categories: String,
}

impl Default for SearxngQueryParams {
    fn default() -> Self {
        Self {
            language: "auto".to_string(),
            safesearch: 0,
            categories: "general".to_string(),
        }
    }
}

impl SearxngQueryParams {
    pub fn from_settings_yaml(contents: &str) -> Self {
        let mut params = Self::default();
        let Some(search) = extract_yaml_section(contents, "search") else {
            return params;
        };

        for line in search.lines() {
            let trimmed = line.trim();
            if let Some(value) = trimmed.strip_prefix("default_lang:") {
                let lang = strip_yaml_scalar(value);
                if !lang.is_empty() {
                    params.language = lang;
                }
            } else if let Some(value) = trimmed.strip_prefix("safe_search:") {
                if let Ok(n) = strip_yaml_scalar(value).parse::<u8>() {
                    params.safesearch = n.min(2);
                }
            }
        }

        params
    }
}

fn extract_yaml_section<'a>(contents: &'a str, section: &str) -> Option<&'a str> {
    let marker = format!("{section}:");
    let start = contents.find(&marker)?;
    let rest = &contents[start + marker.len()..];
    let mut depth = 0usize;
    let mut end = 0usize;
    for line in rest.lines() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            end += line.len() + 1;
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        if depth == 0 {
            depth = indent;
            end += line.len() + 1;
            continue;
        }
        if indent < depth && line.contains(':') {
            break;
        }
        end += line.len() + 1;
    }
    Some(&rest[..end.min(rest.len())])
}

fn strip_yaml_scalar(value: &str) -> String {
    let trimmed = value.split('#').next().unwrap_or("").trim();
    trimmed.trim_matches('"').trim_matches('\'').to_string()
}

pub struct SearxngSearch {
    base_url: String,
    client: reqwest::Client,
    params: SearxngQueryParams,
    max_results: usize,
}

impl SearxngSearch {
    pub fn new(base_url: String, params: SearxngQueryParams, max_results: usize) -> Self {
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            client: reqwest::Client::new(),
            params,
            max_results: max_results.max(1),
        }
    }
}

#[derive(Debug, Deserialize)]
struct SearxngResponse {
    results: Option<Vec<SearxngResult>>,
}

#[derive(Debug, Deserialize)]
struct SearxngResult {
    title: Option<String>,
    url: Option<String>,
    content: Option<String>,
}

#[async_trait]
impl SearchProvider for SearxngSearch {
    async fn search(&self, query: &str, limit: usize) -> Result<SearchResponse> {
        let limit = limit.clamp(1, self.max_results);
        let url = format!("{}/search", self.base_url);

        let response = self
            .client
            .post(&url)
            .form(&[
                ("q", query),
                ("language", self.params.language.as_str()),
                ("time_range", ""),
                ("safesearch", &self.params.safesearch.to_string()),
                ("categories", self.params.categories.as_str()),
                ("format", "json"),
            ])
            .send()
            .await?
            .error_for_status()
            .map_err(|e| AgentError::Search(e.to_string()))?
            .json::<SearxngResponse>()
            .await?;

        let hits = response
            .results
            .unwrap_or_default()
            .into_iter()
            .take(limit)
            .map(|result| SearchHit {
                title: result.title.unwrap_or_default(),
                url: result.url.unwrap_or_default(),
                snippet: result.content.unwrap_or_default(),
            })
            .filter(|hit| !hit.url.is_empty())
            .collect();

        Ok(SearchResponse {
            hits,
            cached_until: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_searxng_json_response() {
        let json = r#"{
            "results": [
                {
                    "title": "Example",
                    "url": "https://example.com",
                    "content": "An example site"
                }
            ]
        }"#;

        let parsed: SearxngResponse = serde_json::from_str(json).unwrap();
        let result = parsed.results.unwrap().pop().unwrap();
        assert_eq!(result.title.as_deref(), Some("Example"));
        assert_eq!(result.url.as_deref(), Some("https://example.com"));
    }

    #[test]
    fn reads_search_defaults_from_settings_yaml() {
        let yaml = r#"
search:
  safe_search: 1
  default_lang: "en"
  formats:
    - json
"#;
        let params = SearxngQueryParams::from_settings_yaml(yaml);
        assert_eq!(params.language, "en");
        assert_eq!(params.safesearch, 1);
        assert_eq!(params.categories, "general");
    }
}
