use crate::config::SearxngResponseFormat;
use crate::error::{AgentError, Result};
use crate::tools::{SearchHit, SearchProvider, SearchResponse};
use async_trait::async_trait;
use scraper::{Html, Selector};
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
    format: SearxngResponseFormat,
}

impl SearxngSearch {
    pub fn new(
        base_url: String,
        params: SearxngQueryParams,
        max_results: usize,
        format: SearxngResponseFormat,
    ) -> Self {
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            client: reqwest::Client::new(),
            params,
            max_results: max_results.max(1),
            format,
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

fn hits_from_json(response: SearxngResponse, limit: usize) -> Vec<SearchHit> {
    response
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
        .collect()
}

fn hits_from_html(body: &str, limit: usize) -> Result<Vec<SearchHit>> {
    let document = Html::parse_document(body);
    let article_sel = Selector::parse("article.result")
        .map_err(|e| AgentError::Search(format!("invalid searxng html selector: {e}")))?;
    let title_sel = Selector::parse("h3 a")
        .map_err(|e| AgentError::Search(format!("invalid searxng html selector: {e}")))?;
    let content_sel = Selector::parse("p.content")
        .map_err(|e| AgentError::Search(format!("invalid searxng html selector: {e}")))?;

    let mut hits = Vec::new();
    for article in document.select(&article_sel) {
        let Some(link) = article.select(&title_sel).next() else {
            continue;
        };
        let url = link.value().attr("href").unwrap_or_default().trim();
        if url.is_empty() {
            continue;
        }

        let title = link.text().collect::<Vec<_>>().join("").trim().to_string();
        let snippet = article
            .select(&content_sel)
            .next()
            .map(|node| node.text().collect::<Vec<_>>().join("").trim().to_string())
            .unwrap_or_default();

        hits.push(SearchHit {
            title,
            url: url.to_string(),
            snippet,
        });

        if hits.len() >= limit {
            break;
        }
    }

    Ok(hits)
}

#[async_trait]
impl SearchProvider for SearxngSearch {
    async fn search(&self, query: &str, limit: usize) -> Result<SearchResponse> {
        let limit = limit.clamp(1, self.max_results);
        let url = format!("{}/search", self.base_url);
        let format = self.format.as_str();

        let response = self
            .client
            .post(&url)
            .form(&[
                ("q", query),
                ("language", self.params.language.as_str()),
                ("time_range", ""),
                ("safesearch", &self.params.safesearch.to_string()),
                ("categories", self.params.categories.as_str()),
                ("format", format),
            ])
            .send()
            .await?
            .error_for_status()
            .map_err(|e| AgentError::Search(e.to_string()))?;

        let hits = match self.format {
            SearxngResponseFormat::Json => {
                let body = response.json::<SearxngResponse>().await?;
                hits_from_json(body, limit)
            }
            SearxngResponseFormat::Html => {
                let body = response.text().await?;
                hits_from_html(&body, limit)?
            }
        };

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
        let hits = hits_from_json(parsed, 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "Example");
        assert_eq!(hits[0].url, "https://example.com");
        assert_eq!(hits[0].snippet, "An example site");
    }

    #[test]
    fn parses_searxng_html_response() {
        let html = r#"<!DOCTYPE html>
<html><body>
<div id="results">
<article class="result result-default">
  <h3><a href="https://example.com">Example</a></h3>
  <p class="content">An example site</p>
</article>
<article class="result result-default">
  <h3><a href="https://example.org">Other</a></h3>
  <p class="content">Another site</p>
</article>
</div>
</body></html>"#;

        let hits = hits_from_html(html, 1).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "Example");
        assert_eq!(hits[0].url, "https://example.com");
        assert_eq!(hits[0].snippet, "An example site");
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
