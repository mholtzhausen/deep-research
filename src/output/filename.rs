use crate::config::Config;
use crate::error::{AgentError, Result};
use rig::client::CompletionClient;
use rig::completion::{CompletionModel, Message};
use rig::message::AssistantContent;
use rig::providers::openai;

const MAX_SLUG_LEN: usize = 60;

/// Ensures the filename ends with `.md`. If another extension is present it is kept and `.md`
/// is appended (e.g. `notes.txt` → `notes.txt.md`).
pub fn normalize_markdown_filename(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return "untitled.md".to_string();
    }
    if trimmed.ends_with(".md") {
        trimmed.to_string()
    } else {
        format!("{trimmed}.md")
    }
}

/// Builds a default save filename: `{timestamp}-{slug}.md`.
pub fn default_save_filename(slug: &str) -> String {
    let timestamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
    let slug = sanitize_slug(slug);
    let stem = if slug.is_empty() {
        "research".to_string()
    } else {
        slug
    };
    normalize_markdown_filename(&format!("{timestamp}-{stem}"))
}

/// Generates a short slug via the configured LLM, falling back to a local slugify of the question.
pub async fn generate_filename_slug(config: &Config, question: &str, answer: &str) -> String {
    match generate_slug_llm(config, question, answer).await {
        Ok(slug) if !slug.is_empty() => slug,
        _ => slugify_fallback(question),
    }
}

async fn generate_slug_llm(config: &Config, question: &str, answer: &str) -> Result<String> {
    let client = openai::Client::builder()
        .base_url(&config.openai_base_url)
        .api_key(&config.openai_api_key)
        .build()
        .map_err(|e| AgentError::Config(format!("failed to build OpenAI client: {e}")))?;

    let completions = client.completions_api();
    let model = completions.completion_model(&config.openai_model);

    let answer_snippet: String = answer
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("")
        .chars()
        .take(200)
        .collect();

    let prompt = format!(
        "Generate a short filesystem-safe slug for saving a research report.\n\
         Rules: lowercase ASCII letters, digits, and hyphens only; no spaces; no file extension; \
         maximum {MAX_SLUG_LEN} characters; summarize the topic.\n\
         Reply with ONLY the slug, nothing else.\n\n\
         Question: {question}\n\
         Summary: {answer_snippet}"
    );

    let request = model
        .completion_request(Message::user(prompt))
        .tool_choice(rig::message::ToolChoice::None)
        .build();

    let response = model.completion(request).await?;
    let text = extract_assistant_text(response);
    Ok(sanitize_slug(&text))
}

fn extract_assistant_text<M>(response: rig::completion::CompletionResponse<M>) -> String {
    response
        .choice
        .iter()
        .filter_map(|content| match content {
            AssistantContent::Text(text) => Some(text.text().to_string()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("")
}

/// Keeps only lowercase ASCII alphanumerics and hyphens, collapsing runs of hyphens.
pub fn sanitize_slug(input: &str) -> String {
    let mut slug = String::new();
    let mut last_hyphen = false;

    for ch in input.trim().to_ascii_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch);
            last_hyphen = false;
        } else if !last_hyphen && !slug.is_empty() {
            slug.push('-');
            last_hyphen = true;
        }
    }

    while slug.ends_with('-') {
        slug.pop();
    }

    if slug.len() > MAX_SLUG_LEN {
        slug.truncate(MAX_SLUG_LEN);
        while slug.ends_with('-') {
            slug.pop();
        }
    }

    slug
}

pub fn slugify_fallback(question: &str) -> String {
    let slug = sanitize_slug(question);
    if slug.is_empty() {
        "research".to_string()
    } else {
        slug
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_markdown_filename_adds_md() {
        assert_eq!(normalize_markdown_filename("report"), "report.md");
        assert_eq!(normalize_markdown_filename("report.md"), "report.md");
        assert_eq!(normalize_markdown_filename("report.txt"), "report.txt.md");
    }

    #[test]
    fn sanitize_slug_strips_invalid_chars() {
        assert_eq!(sanitize_slug("Hello, World!"), "hello-world");
        assert_eq!(sanitize_slug("  Foo---Bar  "), "foo-bar");
    }

    #[test]
    fn default_save_filename_includes_timestamp_and_md() {
        let name = default_save_filename("quantum-computing");
        assert!(name.ends_with(".md"));
        assert!(name.contains("quantum-computing"));
        assert!(name.len() > "quantum-computing.md".len());
    }

    #[test]
    fn slugify_fallback_handles_empty() {
        assert_eq!(slugify_fallback("???"), "research");
    }
}
