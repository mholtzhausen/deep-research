use crate::cache::{
    compute_content_ttl, content_cache_key, format_cached_domain_blacklist, format_cached_error,
    parse_content_format, ContentCache, ContentCacheConfig, UrlErrorCache, UrlErrorCacheConfig,
    UrlErrorCode,
};
use rig::completion::ToolDefinition;
use rig::tool::Tool;
use serde::Deserialize;
use std::sync::Arc;
use std::time::Duration;
use url::Url;

const MAX_TEXT_CHARS: usize = 8_000;

#[derive(Debug, thiserror::Error)]
#[error("fetch failed: {0}")]
pub struct FetchUrlToolError(String);

#[derive(Debug)]
struct ClassifiedFetchError {
    code: UrlErrorCode,
    message: String,
}

#[derive(Clone)]
pub struct FetchUrlTool {
    max_bytes: usize,
    client: reqwest::Client,
    cache: Option<Arc<ContentCache>>,
    cache_config: ContentCacheConfig,
    url_error_cache: Option<Arc<UrlErrorCache>>,
    url_error_config: UrlErrorCacheConfig,
}

impl FetchUrlTool {
    pub fn new(
        timeout: Duration,
        max_bytes: usize,
        cache_config: ContentCacheConfig,
        cache: Option<Arc<ContentCache>>,
        url_error_config: UrlErrorCacheConfig,
        url_error_cache: Option<Arc<UrlErrorCache>>,
    ) -> Self {
        let client = reqwest::Client::builder()
            .timeout(timeout)
            .redirect(reqwest::redirect::Policy::limited(5))
            .user_agent("Mozilla/5.0 (compatible; deep-research/0.1)")
            .build()
            .expect("failed to build HTTP client");

        Self {
            max_bytes,
            client,
            cache,
            cache_config,
            url_error_cache,
            url_error_config,
        }
    }

    fn validate_url(url: &str) -> Result<Url, ClassifiedFetchError> {
        let parsed = Url::parse(url).map_err(|e| ClassifiedFetchError {
            code: UrlErrorCode::Validation,
            message: e.to_string(),
        })?;
        match parsed.scheme() {
            "http" | "https" => Ok(parsed),
            other => Err(ClassifiedFetchError {
                code: UrlErrorCode::Validation,
                message: format!(
                    "unsupported URL scheme `{other}`; only http and https are allowed"
                ),
            }),
        }
    }

    async fn fetch_and_extract(&self, url: &str) -> Result<String, ClassifiedFetchError> {
        let parsed = Self::validate_url(url)?;

        let response = self
            .client
            .get(parsed.clone())
            .send()
            .await
            .map_err(|e| ClassifiedFetchError {
                code: UrlErrorCode::from_reqwest_error(&e),
                message: e.to_string(),
            })?;

        if !response.status().is_success() {
            let status = response.status().as_u16();
            return Err(ClassifiedFetchError {
                code: UrlErrorCode::from_http_status(status),
                message: format!("HTTP status {status}"),
            });
        }

        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(normalize_content_type);

        let bytes = response
            .bytes()
            .await
            .map_err(|e| ClassifiedFetchError {
                code: UrlErrorCode::from_reqwest_error(&e),
                message: e.to_string(),
            })?;

        if bytes.len() > self.max_bytes {
            return Err(ClassifiedFetchError {
                code: UrlErrorCode::Oversize,
                message: format!(
                    "response body exceeds limit of {} bytes",
                    self.max_bytes
                ),
            });
        }

        let text = extract_text(&bytes, parsed.as_str(), content_type.as_deref())?;
        let format = if is_pdf(content_type.as_deref(), parsed.as_str(), &bytes) {
            "PDF"
        } else {
            "HTML"
        };

        let mut output = format!("Source: {url}\nFormat: {format}\n\n{text}");
        if truncate_to_chars(&mut output, MAX_TEXT_CHARS) {
            output.push_str("\n\n[truncated]");
        }

        Ok(output)
    }
}

/// Truncates `s` to at most `max_chars` Unicode scalar values, always cutting on a
/// UTF-8 char boundary. Returns `true` when the string was shortened. Using a byte
/// index from `char_indices` guarantees `String::truncate` never panics on multi-byte text.
fn truncate_to_chars(s: &mut String, max_chars: usize) -> bool {
    match s.char_indices().nth(max_chars) {
        Some((byte_idx, _)) => {
            s.truncate(byte_idx);
            true
        }
        None => false,
    }
}

fn normalize_content_type(value: &str) -> String {
    value
        .split(';')
        .next()
        .unwrap_or(value)
        .trim()
        .to_ascii_lowercase()
}

fn is_pdf(content_type: Option<&str>, url: &str, bytes: &[u8]) -> bool {
    if matches!(
        content_type,
        Some(ct) if ct == "application/pdf" || ct.ends_with("+pdf")
    ) {
        return true;
    }

    if Url::parse(url)
        .ok()
        .and_then(|parsed| {
            parsed
                .path_segments()
                .and_then(|segments| segments.last().map(str::to_ascii_lowercase))
        })
        .is_some_and(|name| name.ends_with(".pdf"))
    {
        return true;
    }

    bytes.starts_with(b"%PDF-")
}

fn extract_text(bytes: &[u8], url: &str, content_type: Option<&str>) -> Result<String, ClassifiedFetchError> {
    if is_pdf(content_type, url, bytes) {
        let text = pdf_extract::extract_text_from_mem(bytes).map_err(|e| {
            ClassifiedFetchError {
                code: UrlErrorCode::Extraction,
                message: format!("pdf text extraction failed: {e}"),
            }
        })?;

        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(ClassifiedFetchError {
                code: UrlErrorCode::Extraction,
                message: "pdf contained no extractable text (may be scanned/image-only)".into(),
            });
        }

        return Ok(trimmed.to_string());
    }

    Ok(html2text::from_read(bytes, 120))
}

#[derive(Debug, Deserialize)]
pub struct FetchUrlArgs {
    pub url: String,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct FetchUrlOutput {
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cached_until: Option<String>,
}

impl Tool for FetchUrlTool {
    const NAME: &'static str = "fetch_url";

    type Error = FetchUrlToolError;
    type Args = FetchUrlArgs;
    type Output = FetchUrlOutput;

    async fn definition(&self, _prompt: String) -> ToolDefinition {
        ToolDefinition {
            name: Self::NAME.to_string(),
            description:
                "Fetch a URL and return its content as plain text. Supports HTML pages and PDF documents."
                    .to_string(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "url": {
                        "type": "string",
                        "description": "HTTP or HTTPS URL to fetch (HTML or PDF)"
                    }
                },
                "required": ["url"]
            }),
        }
    }

    async fn call(&self, args: Self::Args) -> std::result::Result<Self::Output, Self::Error> {
        let url = args.url.trim();
        let cache_key = content_cache_key(url);

        if self.cache_config.enabled {
            if let Some(cache) = &self.cache {
                if let Some((content, expires_at)) = cache.get(&cache_key) {
                    tracing::debug!(url = %url, "content cache hit");
                    return Ok(FetchUrlOutput {
                        content,
                        cached_until: Some(crate::cache::format_cached_until(expires_at)),
                    });
                }
            }
        }

        if self.url_error_config.enabled {
            if let Some(cache) = &self.url_error_cache {
                if let Some(cached) = cache.get(url) {
                    tracing::debug!(url = %url, "url error cache hit");
                    return Err(FetchUrlToolError(format_cached_error(&cached)));
                }
            }
        }

        match self.fetch_and_extract(url).await {
            Ok(content) => {
                if let Some(cache) = &self.url_error_cache {
                    cache.remove(url);
                    cache.clear_domain(url);
                }

                if self.cache_config.enabled {
                    if let Some(cache) = &self.cache {
                        let format = parse_content_format(&content);
                        let ttl = compute_content_ttl(
                            url,
                            &content,
                            format,
                            self.cache_config.min_ttl,
                            self.cache_config.max_ttl,
                        );
                        cache.put(&cache_key, url, &content, format, ttl);
                    }
                }

                Ok(FetchUrlOutput {
                    content,
                    cached_until: None,
                })
            }
            Err(err) => {
                if self.url_error_config.enabled {
                    if let Some(cache) = &self.url_error_cache {
                        let ttl = self.url_error_config.ttl.ttl_for(&err.code);
                        cache.put(url, &err.code, &err.message, ttl);
                    }
                }

                if self.url_error_config.domains.enabled {
                    if let Some(cache) = &self.url_error_cache {
                        if let Some(blacklisted) =
                            cache.record_domain_error(url, &self.url_error_config.domains)
                        {
                            return Err(FetchUrlToolError(format_cached_domain_blacklist(
                                &blacklisted,
                            )));
                        }
                    }
                }

                Err(FetchUrlToolError(err.message))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_http_schemes() {
        assert!(matches!(
            FetchUrlTool::validate_url("file:///etc/passwd"),
            Err(ClassifiedFetchError {
                code: UrlErrorCode::Validation,
                ..
            })
        ));
        assert!(FetchUrlTool::validate_url("https://example.com").is_ok());
    }

    #[test]
    fn truncate_to_chars_respects_char_boundaries() {
        // Multi-byte characters must not cause a mid-codepoint panic.
        let mut s = "é".repeat(10);
        let truncated = truncate_to_chars(&mut s, 4);
        assert!(truncated);
        assert_eq!(s.chars().count(), 4);
        assert_eq!(s, "éééé");
    }

    #[test]
    fn truncate_to_chars_leaves_short_strings() {
        let mut s = "hello".to_string();
        assert!(!truncate_to_chars(&mut s, 8));
        assert_eq!(s, "hello");
    }

    #[test]
    fn extracts_text_from_html() {
        let html = b"<html><body><h1>Title</h1><p>Hello world</p></body></html>";
        let text = extract_text(html, "https://example.com", Some("text/html")).unwrap();
        assert!(text.contains("Title"));
        assert!(text.contains("Hello world"));
    }

    #[test]
    fn detects_pdf_by_content_type() {
        assert!(is_pdf(Some("application/pdf"), "https://example.com/doc", b"not a pdf"));
    }

    #[test]
    fn detects_pdf_by_url_suffix() {
        assert!(is_pdf(None, "https://example.com/paper.pdf", b"<html>"));
    }

    #[test]
    fn detects_pdf_by_magic_bytes() {
        assert!(is_pdf(None, "https://example.com/download?id=1", b"%PDF-1.4"));
    }

    #[test]
    fn extracts_text_from_pdf_fixture() {
        let bytes = std::fs::read("tests/fixtures/simple.pdf").expect("pdf fixture");
        let text = extract_text(&bytes, "https://example.com/simple.pdf", Some("application/pdf"))
            .expect("pdf extraction");
        assert!(text.contains("Hello PDF"));
    }
}
