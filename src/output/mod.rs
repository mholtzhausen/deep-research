mod filename;

use crate::cache::set_private_file_permissions;
use crate::error::{AgentError, Result};
use std::path::{Path, PathBuf};

pub use filename::{
    default_save_filename, generate_filename_slug, normalize_markdown_filename, slugify_fallback,
};

/// Returns `path` when it does not exist; otherwise inserts a UTC timestamp before the extension.
pub fn resolve_output_path(path: &Path) -> PathBuf {
    if !path.is_file() {
        return path.to_path_buf();
    }

    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let extension = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let timestamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");

    path.with_file_name(format!("{stem}-{timestamp}{extension}"))
}

pub fn format_markdown(question: &str, answer: &str) -> String {
    let generated = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ");
    format!(
        "# Deep Research\n\n\
         **Question:** {question}\n\n\
         **Generated:** {generated}\n\n\
         ---\n\n\
         {answer}\n"
    )
}

/// Writes markdown output to `path`, creating parent directories as needed.
/// Returns the final path written (may differ from `path` when a timestamp suffix is applied).
pub fn write_markdown_output(path: &Path, question: &str, answer: &str) -> Result<PathBuf> {
    if path.is_dir() {
        return Err(AgentError::Output(format!(
            "output path is a directory: `{}`",
            path.display()
        )));
    }

    let resolved = resolve_output_path(path);
    if let Some(parent) = resolved.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| {
                AgentError::Output(format!(
                    "failed to create output directory `{}`: {e}",
                    parent.display()
                ))
            })?;
        }
    }

    let content = format_markdown(question, answer);
    std::fs::write(&resolved, &content).map_err(|e| {
        AgentError::Output(format!(
            "failed to write output to `{}`: {e}",
            resolved.display()
        ))
    })?;
    set_private_file_permissions(&resolved);

    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn resolve_output_path_unchanged_when_missing() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("report.md");
        assert_eq!(resolve_output_path(&path), path);
    }

    #[test]
    fn resolve_output_path_adds_timestamp_when_exists() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("report.md");
        fs::write(&path, "existing").unwrap();

        let resolved = resolve_output_path(&path);
        assert_ne!(resolved, path);
        assert!(resolved
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("report-"));
        assert_eq!(resolved.extension().unwrap(), "md");
    }

    #[test]
    fn resolve_output_path_handles_no_extension() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("README");
        fs::write(&path, "existing").unwrap();

        let resolved = resolve_output_path(&path);
        assert!(resolved
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("README-"));
        assert!(resolved.extension().is_none());
    }

    #[test]
    fn format_markdown_includes_question_and_answer() {
        let md = format_markdown("What is Rust?", "Rust is a systems language.");
        assert!(md.contains("# Deep Research"));
        assert!(md.contains("**Question:** What is Rust?"));
        assert!(md.contains("**Generated:**"));
        assert!(md.contains("Rust is a systems language."));
    }

    #[test]
    fn write_markdown_output_creates_parent_dirs() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("nested").join("out.md");

        let written = write_markdown_output(&path, "Q?", "A.").unwrap();
        assert_eq!(written, path);
        let content = fs::read_to_string(&path).unwrap();
        assert!(content.contains("**Question:** Q?"));
        assert!(content.contains("A."));
    }

    #[test]
    fn write_markdown_output_rejects_directory_path() {
        let dir = TempDir::new().unwrap();
        let err = write_markdown_output(dir.path(), "Q?", "A.")
            .unwrap_err()
            .to_string();
        assert!(err.contains("directory"));
    }
}
