use crate::error::{AgentError, Result};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

macro_rules! bundled_prompt {
    ($name:literal) => {
        include_str!(concat!("../../assets/prompts/", $name, ".txt"))
    };
}

const PROMPT_NAMES: &[&str] = &[
    "preamble",
    "budget_warning",
    "tool_budget_dropped",
    "tool_limits_exhausted",
    "synthesize",
    "search_limit_reached",
    "url_read_limit_reached",
];

fn bundled_prompts() -> HashMap<&'static str, &'static str> {
    HashMap::from([
        ("preamble", bundled_prompt!("preamble")),
        ("budget_warning", bundled_prompt!("budget_warning")),
        ("tool_budget_dropped", bundled_prompt!("tool_budget_dropped")),
        ("tool_limits_exhausted", bundled_prompt!("tool_limits_exhausted")),
        ("synthesize", bundled_prompt!("synthesize")),
        ("search_limit_reached", bundled_prompt!("search_limit_reached")),
        ("url_read_limit_reached", bundled_prompt!("url_read_limit_reached")),
    ])
}

/// Agent-facing prompt templates loaded from `{config_dir}/prompts/`.
#[derive(Debug, Clone)]
pub struct AgentPrompts {
    preamble: String,
    budget_warning: String,
    tool_budget_dropped: String,
    tool_limits_exhausted: String,
    synthesize: String,
    search_limit_reached: String,
    url_read_limit_reached: String,
}

impl AgentPrompts {
    /// Loads prompts from the config directory, seeding bundled defaults on first run.
    pub fn load(config_dir: &Path) -> Result<Self> {
        let prompts_dir = ensure_layout(config_dir)?;
        Self::read_from_dir(&prompts_dir)
    }

    /// Uses bundled defaults without touching the filesystem (for tests).
    pub fn bundled() -> Self {
        let defaults = bundled_prompts();
        Self::from_map(&defaults)
    }

    pub fn preamble(&self) -> &str {
        self.preamble.trim()
    }

    pub fn budget_warning(&self, remaining: usize) -> String {
        render(&self.budget_warning, &[("remaining", &remaining.to_string())])
    }

    pub fn tool_budget_dropped(&self, dropped: usize) -> String {
        render(&self.tool_budget_dropped, &[("dropped", &dropped.to_string())])
    }

    pub fn tool_limits_exhausted(&self) -> String {
        self.tool_limits_exhausted.trim().to_string()
    }

    pub fn synthesize(&self) -> String {
        self.synthesize.trim().to_string()
    }

    pub fn search_limit_reached(&self, max_searches: usize) -> String {
        render(
            &self.search_limit_reached,
            &[("max_searches", &max_searches.to_string())],
        )
    }

    pub fn url_read_limit_reached(&self, max_url_reads: usize) -> String {
        render(
            &self.url_read_limit_reached,
            &[("max_url_reads", &max_url_reads.to_string())],
        )
    }

    fn read_from_dir(prompts_dir: &Path) -> Result<Self> {
        let mut loaded = HashMap::new();
        for name in PROMPT_NAMES {
            let path = prompts_dir.join(format!("{name}.txt"));
            let content = std::fs::read_to_string(&path).map_err(|e| {
                AgentError::Config(format!(
                    "failed to read prompt `{}`: {e}",
                    path.display()
                ))
            })?;
            loaded.insert(*name, content);
        }
        Self::from_owned_map(loaded)
    }

    fn from_map(prompts: &HashMap<&str, &str>) -> Self {
        Self {
            preamble: prompts["preamble"].to_string(),
            budget_warning: prompts["budget_warning"].to_string(),
            tool_budget_dropped: prompts["tool_budget_dropped"].to_string(),
            tool_limits_exhausted: prompts["tool_limits_exhausted"].to_string(),
            synthesize: prompts["synthesize"].to_string(),
            search_limit_reached: prompts["search_limit_reached"].to_string(),
            url_read_limit_reached: prompts["url_read_limit_reached"].to_string(),
        }
    }

    fn from_owned_map(mut prompts: HashMap<&str, String>) -> Result<Self> {
        for name in PROMPT_NAMES {
            if !prompts.contains_key(name) {
                return Err(AgentError::Config(format!(
                    "missing required prompt `{name}`"
                )));
            }
        }

        Ok(Self {
            preamble: prompts.remove("preamble").expect("checked"),
            budget_warning: prompts.remove("budget_warning").expect("checked"),
            tool_budget_dropped: prompts
                .remove("tool_budget_dropped")
                .expect("checked"),
            tool_limits_exhausted: prompts
                .remove("tool_limits_exhausted")
                .expect("checked"),
            synthesize: prompts.remove("synthesize").expect("checked"),
            search_limit_reached: prompts
                .remove("search_limit_reached")
                .expect("checked"),
            url_read_limit_reached: prompts
                .remove("url_read_limit_reached")
                .expect("checked"),
        })
    }
}

/// Creates `{config_dir}/prompts/` and copies bundled defaults for any missing files.
pub fn ensure_layout(config_dir: &Path) -> Result<PathBuf> {
    let prompts_dir = config_dir.join("prompts");
    std::fs::create_dir_all(&prompts_dir).map_err(|e| {
        AgentError::Config(format!(
            "failed to create prompts directory `{}`: {e}",
            prompts_dir.display()
        ))
    })?;

    let bundled = bundled_prompts();
    for name in PROMPT_NAMES {
        let path = prompts_dir.join(format!("{name}.txt"));
        if path.is_file() {
            continue;
        }
        std::fs::write(&path, bundled[name]).map_err(|e| {
            AgentError::Config(format!(
                "failed to write prompt `{}`: {e}",
                path.display()
            ))
        })?;
    }

    Ok(prompts_dir)
}

fn render(template: &str, vars: &[(&str, &str)]) -> String {
    let mut out = template.to_string();
    for (key, value) in vars {
        out = out.replace(&format!("{{{key}}}"), value);
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_prompts_are_non_empty() {
        let prompts = AgentPrompts::bundled();
        assert!(!prompts.preamble().is_empty());
        assert!(prompts.budget_warning(3).contains('3'));
        assert!(prompts.tool_budget_dropped(2).contains('2'));
        assert!(!prompts.tool_limits_exhausted().is_empty());
        assert!(!prompts.synthesize().is_empty());
        assert!(prompts.search_limit_reached(5).contains('5'));
        assert!(prompts.url_read_limit_reached(10).contains("10"));
    }

    #[test]
    fn ensure_layout_seeds_missing_prompts() {
        let dir = tempfile::TempDir::new().unwrap();
        let prompts_dir = ensure_layout(dir.path()).unwrap();
        for name in PROMPT_NAMES {
            let path = prompts_dir.join(format!("{name}.txt"));
            assert!(path.is_file(), "missing {name}");
            assert!(!std::fs::read_to_string(path).unwrap().trim().is_empty());
        }
    }

    #[test]
    fn ensure_layout_preserves_existing_prompts() {
        let dir = tempfile::TempDir::new().unwrap();
        let prompts_dir = dir.path().join("prompts");
        std::fs::create_dir_all(&prompts_dir).unwrap();
        let custom = "Custom preamble for testing.";
        std::fs::write(prompts_dir.join("preamble.txt"), custom).unwrap();

        let loaded = AgentPrompts::load(dir.path()).unwrap();
        assert_eq!(loaded.preamble(), custom);
    }
}
