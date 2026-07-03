mod defaults;
mod file;

use crate::error::{AgentError, Result};
use file::{default_config_path, read_file_config, FileConfig};
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchProviderKind {
    Brave,
    Serp,
    Serper,
}

impl SearchProviderKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Brave => "brave",
            Self::Serp => "serp",
            Self::Serper => "serper",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Brave => "Brave",
            Self::Serp => "SerpAPI",
            Self::Serper => "Serper",
        }
    }

    pub fn parse(value: &str) -> Result<Self> {
        match value.to_ascii_lowercase().as_str() {
            "brave" => Ok(Self::Brave),
            "serp" | "serpapi" | "serp-api" => Ok(Self::Serp),
            "serper" => Ok(Self::Serper),
            other => Err(AgentError::Config(format!(
                "invalid search provider `{other}`; expected `brave`, `serp`, or `serper`"
            ))),
        }
    }
}

pub fn search_provider_display_name(id: &str) -> &'static str {
    match id {
        "searxng" => "SearXNG",
        "brave" => "Brave",
        "serp" => "SerpAPI",
        "serper" => "Serper",
        _ => "Unknown",
    }
}

#[derive(Debug, Clone)]
pub struct SearxngConfig {
    pub prefer_searxng: bool,
    pub startup_timeout_secs: u64,
    pub max_search_results: usize,
    pub max_searches: usize,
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
    pub search_cache: crate::cache::SearchCacheConfig,
    pub searxng: SearxngConfig,
    pub config_path: std::path::PathBuf,
}

impl Config {
    pub fn load() -> Result<Self> {
        Self::load_from(&default_config_path()?)
    }

    pub fn load_from(path: &Path) -> Result<Self> {
        let file_config = read_file_config(path)?;
        Self::from_file_config(path, file_config)
    }

    fn from_file_config(path: &Path, file: FileConfig) -> Result<Self> {
        let config_path = path.to_path_buf();

        if file.openai.model.trim().is_empty() {
            return Err(AgentError::Config(format!(
                "`openai.model` is required in `{}`",
                config_path.display()
            )));
        }

        let search_provider = SearchProviderKind::parse(&file.search.provider)?;

        let brave_api_key = non_empty_option(&file.search.brave_api_key);
        let serp_api_key = non_empty_option(&file.search.serp_api_key);
        let serper_api_key = non_empty_option(&file.search.serper_api_key);

        if !file.searxng.prefer_searxng {
            validate_search_provider_keys(
                search_provider,
                &brave_api_key,
                &serp_api_key,
                &serper_api_key,
                &config_path,
            )?;
        }

        if file.agent.max_tool_calls == 0 {
            return Err(AgentError::Config(format!(
                "`agent.max_tool_calls` must be greater than zero in `{}`",
                config_path.display()
            )));
        }

        if file.fetch.timeout_secs == 0 {
            return Err(AgentError::Config(format!(
                "`fetch.timeout_secs` must be greater than zero in `{}`",
                config_path.display()
            )));
        }

        if file.fetch.max_bytes == 0 {
            return Err(AgentError::Config(format!(
                "`fetch.max_bytes` must be greater than zero in `{}`",
                config_path.display()
            )));
        }

        let search_cache = validate_search_cache(&file.cache.search, &config_path)?;
        let searxng = validate_searxng(&file.searxng, &config_path)?;

        Ok(Self {
            openai_base_url: file.openai.base_url,
            openai_api_key: file.openai.api_key,
            openai_model: file.openai.model,
            search_provider,
            brave_api_key,
            serp_api_key,
            serper_api_key,
            max_tool_calls: file.agent.max_tool_calls,
            fetch_timeout: Duration::from_secs(file.fetch.timeout_secs),
            fetch_max_bytes: file.fetch.max_bytes,
            search_cache,
            searxng,
            config_path,
        })
    }

    pub fn search_fallback_available(&self) -> bool {
        search_fallback_available(
            self.search_provider,
            &self.brave_api_key,
            &self.serp_api_key,
            &self.serper_api_key,
        )
    }

    pub fn config_dir(&self) -> std::path::PathBuf {
        file::config_dir_for(&self.config_path)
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
            if !self.searxng.prefer_searxng {
                validate_search_provider_keys(
                    search_provider,
                    &self.brave_api_key,
                    &self.serp_api_key,
                    &self.serper_api_key,
                    &self.config_path,
                )?;
            }
        }

        Ok(self)
    }
}

fn non_empty_option(value: &str) -> Option<String> {
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

fn search_fallback_available(
    search_provider: SearchProviderKind,
    brave_api_key: &Option<String>,
    serp_api_key: &Option<String>,
    serper_api_key: &Option<String>,
) -> bool {
    match search_provider {
        SearchProviderKind::Brave => brave_api_key.is_some(),
        SearchProviderKind::Serp => serp_api_key.is_some(),
        SearchProviderKind::Serper => serper_api_key.is_some(),
    }
}

fn validate_search_provider_keys(
    search_provider: SearchProviderKind,
    brave_api_key: &Option<String>,
    serp_api_key: &Option<String>,
    serper_api_key: &Option<String>,
    config_path: &Path,
) -> Result<()> {
    match search_provider {
        SearchProviderKind::Brave if brave_api_key.is_none() => {
            return Err(AgentError::Config(format!(
                "`search.brave_api_key` is required when search.provider is `brave` in `{}`",
                config_path.display()
            )));
        }
        SearchProviderKind::Serp if serp_api_key.is_none() => {
            return Err(AgentError::Config(format!(
                "`search.serp_api_key` is required when search.provider is `serp` in `{}`",
                config_path.display()
            )));
        }
        SearchProviderKind::Serper if serper_api_key.is_none() => {
            return Err(AgentError::Config(format!(
                "`search.serper_api_key` is required when search.provider is `serper` in `{}`",
                config_path.display()
            )));
        }
        _ => {}
    }
    Ok(())
}

fn validate_searxng(searxng: &file::SearxngSection, config_path: &Path) -> Result<SearxngConfig> {
    if searxng.startup_timeout_secs == 0 {
        return Err(AgentError::Config(format!(
            "`searxng.startup_timeout_secs` must be greater than zero in `{}`",
            config_path.display()
        )));
    }

    if searxng.max_search_results == 0 {
        return Err(AgentError::Config(format!(
            "`searxng.max_search_results` must be greater than zero in `{}`",
            config_path.display()
        )));
    }

    if searxng.max_searches == 0 {
        return Err(AgentError::Config(format!(
            "`searxng.max_searches` must be greater than zero in `{}`",
            config_path.display()
        )));
    }

    Ok(SearxngConfig {
        prefer_searxng: searxng.prefer_searxng,
        startup_timeout_secs: searxng.startup_timeout_secs,
        max_search_results: searxng.max_search_results,
        max_searches: searxng.max_searches,
    })
}

fn validate_search_cache(
    cache: &file::SearchCacheSection,
    config_path: &Path,
) -> Result<crate::cache::SearchCacheConfig> {
    if cache.min_ttl_secs == 0 {
        return Err(AgentError::Config(format!(
            "`cache.search.min_ttl_secs` must be greater than zero in `{}`",
            config_path.display()
        )));
    }

    if cache.max_ttl_secs < cache.min_ttl_secs {
        return Err(AgentError::Config(format!(
            "`cache.search.max_ttl_secs` must be >= `cache.search.min_ttl_secs` in `{}`",
            config_path.display()
        )));
    }

    Ok(crate::cache::SearchCacheConfig {
        enabled: cache.enabled,
        min_ttl: Duration::from_secs(cache.min_ttl_secs),
        max_ttl: Duration::from_secs(cache.max_ttl_secs),
    })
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

    #[test]
    fn with_overrides_applies_cli_values() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("config.yml");
        std::fs::write(
            &path,
            r#"
openai:
  model: file-model
search:
  provider: serp
  serp_api_key: key
  serper_api_key: serper-key
agent:
  max_tool_calls: 20
"#,
        )
        .unwrap();

        let config = Config::load_from(&path)
            .unwrap()
            .with_overrides(
                Some("cli-model".to_string()),
                Some(10),
                Some(SearchProviderKind::Serper),
            )
            .unwrap();

        assert_eq!(config.openai_model, "cli-model");
        assert_eq!(config.max_tool_calls, 10);
        assert_eq!(config.search_provider, SearchProviderKind::Serper);
    }

    #[test]
    fn search_provider_display_names() {
        assert_eq!(search_provider_display_name("searxng"), "SearXNG");
        assert_eq!(search_provider_display_name("brave"), "Brave");
        assert_eq!(SearchProviderKind::Serper.display_name(), "Serper");
    }

    #[test]
    fn allows_missing_search_keys_when_searxng_preferred() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("config.yml");
        std::fs::write(
            &path,
            r#"
openai:
  model: test-model
searxng:
  prefer_searxng: true
search:
  provider: serp
agent:
  max_tool_calls: 20
"#,
        )
        .unwrap();

        let config = Config::load_from(&path).unwrap();
        assert!(config.searxng.prefer_searxng);
        assert!(!config.search_fallback_available());
    }

    #[test]
    fn rejects_invalid_search_cache_ttl() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("config.yml");
        std::fs::write(
            &path,
            r#"
openai:
  model: test-model
search:
  provider: serp
  serp_api_key: key
cache:
  search:
    min_ttl_secs: 3600
    max_ttl_secs: 60
"#,
        )
        .unwrap();

        let err = Config::load_from(&path).unwrap_err().to_string();
        assert!(err.contains("max_ttl_secs"));
    }
}
