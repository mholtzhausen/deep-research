use crate::error::{AgentError, Result};
use rig::completion::ToolDefinition;
use rig::tool::Tool;
use serde::Deserialize;
use std::time::Duration;
use url::Url;

const MAX_TEXT_CHARS: usize = 8_000;

#[derive(Debug, thiserror::Error)]
#[error("fetch failed: {0}")]
pub struct FetchUrlToolError(String);

#[derive(Clone)]
pub struct FetchUrlTool {
    max_bytes: usize,
    client: reqwest::Client,
}

impl FetchUrlTool {
    pub fn new(timeout: Duration, max_bytes: usize) -> Self {
        let client = reqwest::Client::builder()
            .timeout(timeout)
            .redirect(reqwest::redirect::Policy::limited(5))
            .user_agent("Mozilla/5.0 (compatible; deep-research/0.1)")
            .build()
            .expect("failed to build HTTP client");

        Self { max_bytes, client }
    }

    fn validate_url(url: &str) -> Result<Url> {
        let parsed = Url::parse(url).map_err(|e| AgentError::Fetch(e.to_string()))?;
        match parsed.scheme() {
            "http" | "https" => Ok(parsed),
            other => Err(AgentError::Fetch(format!(
                "unsupported URL scheme `{other}`; only http and https are allowed"
            ))),
        }
    }

    async fn fetch_and_extract(&self, url: &str) -> Result<String> {
        let parsed = Self::validate_url(url)?;

        let response = self
            .client
            .get(parsed.clone())
            .send()
            .await?
            .error_for_status()
            .map_err(|e| AgentError::Fetch(e.to_string()))?;

        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(normalize_content_type);

        let bytes = response
            .bytes()
            .await
            .map_err(|e| AgentError::Fetch(e.to_string()))?;

        if bytes.len() > self.max_bytes {
            return Err(AgentError::Fetch(format!(
                "response body exceeds limit of {} bytes",
                self.max_bytes
            )));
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

fn extract_text(bytes: &[u8], url: &str, content_type: Option<&str>) -> Result<String> {
    if is_pdf(content_type, url, bytes) {
        let text = pdf_extract::extract_text_from_mem(bytes).map_err(|e| {
            AgentError::Fetch(format!("pdf text extraction failed: {e}"))
        })?;

        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(AgentError::Fetch(
                "pdf contained no extractable text (may be scanned/image-only)".into(),
            ));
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
        let content = self
            .fetch_and_extract(&args.url)
            .await
            .map_err(|e| FetchUrlToolError(e.to_string()))?;

        Ok(FetchUrlOutput {
            content,
            cached_until: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_http_schemes() {
        assert!(FetchUrlTool::validate_url("file:///etc/passwd").is_err());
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
