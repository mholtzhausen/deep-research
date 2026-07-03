mod defaults;
mod file;

use crate::error::{AgentError, Result};
use file::{default_config_path, read_file_config, FileConfig};
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenAiProvider {
    OpenAi,
    Lms,
}

impl OpenAiProvider {
    /// Resolves `openai.provider` from config. Unknown or empty values default to OpenAI.
    pub fn resolve(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "lms" => Self::Lms,
            _ => Self::OpenAi,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Lms => "lms",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchProviderId {
    Searxng,
    Brave,
    Serp,
    Serper,
}

impl SearchProviderId {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Searxng => "searxng",
            Self::Brave => "brave",
            Self::Serp => "serp",
            Self::Serper => "serper",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Searxng => "SearXNG",
            Self::Brave => "Brave",
            Self::Serp => "SerpAPI",
            Self::Serper => "Serper",
        }
    }

    pub fn parse(value: &str) -> Result<Self> {
        match value.to_ascii_lowercase().as_str() {
            "searxng" => Ok(Self::Searxng),
            "brave" => Ok(Self::Brave),
            "serp" | "serpapi" | "serp-api" => Ok(Self::Serp),
            "serper" => Ok(Self::Serper),
            other => Err(AgentError::Config(format!(
                "invalid search provider `{other}`; expected `searxng`, `brave`, `serp`, or `serper`"
            ))),
        }
    }
}

/// CLI override type — API providers only (SearXNG is configured via the providers list).
pub type SearchProviderKind = SearchProviderId;

pub fn search_provider_display_name(id: &str) -> &'static str {
    match id {
        "searxng" => "SearXNG",
        "brave" => "Brave",
        "serp" => "SerpAPI",
        "serper" => "Serper",
        _ => "Unknown",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearxngResponseFormat {
    Json,
    Html,
}

impl SearxngResponseFormat {
    pub fn parse(value: &str) -> Result<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "json" => Ok(Self::Json),
            "html" => Ok(Self::Html),
            other => Err(AgentError::Config(format!(
                "invalid `search.searxng.format` `{other}`; expected `json` or `html`"
            ))),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Html => "html",
        }
    }
}

#[derive(Debug, Clone)]
pub struct SearxngProviderConfig {
    pub host: Option<String>,
    pub startup_timeout_secs: u64,
    pub max_search_results: usize,
    pub max_searches: usize,
    pub format: SearxngResponseFormat,
    pub delay: u64,
}

#[derive(Debug, Clone)]
pub struct ApiProviderConfig {
    pub api_key: Option<String>,
    pub max_search_results: usize,
    pub max_searches: usize,
}

#[derive(Debug, Clone)]
pub struct SearchConfig {
    pub providers: Vec<SearchProviderId>,
    pub searxng: SearxngProviderConfig,
    pub brave: ApiProviderConfig,
    pub serp: ApiProviderConfig,
    pub serper: ApiProviderConfig,
}

impl SearchConfig {
    pub fn limits_for_label(&self, label: &str) -> (usize, usize) {
        match label {
            "searxng" => (
                self.searxng.max_search_results,
                self.searxng.max_searches,
            ),
            "brave" => (self.brave.max_search_results, self.brave.max_searches),
            "serp" => (self.serp.max_search_results, self.serp.max_searches),
            "serper" => (self.serper.max_search_results, self.serper.max_searches),
            _ => (10, 10),
        }
    }

    pub fn api_provider(&self, id: SearchProviderId) -> &ApiProviderConfig {
        match id {
            SearchProviderId::Brave => &self.brave,
            SearchProviderId::Serp => &self.serp,
            SearchProviderId::Serper => &self.serper,
            SearchProviderId::Searxng => {
                panic!("api_provider called with Searxng")
            }
        }
    }

    pub fn provider_configured(&self, id: SearchProviderId) -> bool {
        match id {
            SearchProviderId::Searxng => true,
            SearchProviderId::Brave => self.brave.api_key.is_some(),
            SearchProviderId::Serp => self.serp.api_key.is_some(),
            SearchProviderId::Serper => self.serper.api_key.is_some(),
        }
    }

    pub fn any_fallback_available(&self) -> bool {
        self.providers
            .iter()
            .any(|&id| self.provider_configured(id))
    }
}

#[derive(Debug, Clone)]
pub struct PersistenceConfig {
    pub enabled: bool,
    pub path: Option<std::path::PathBuf>,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub openai_base_url: String,
    pub openai_api_key: String,
    pub openai_model: String,
    pub openai_provider: OpenAiProvider,
    pub persistence: PersistenceConfig,
    pub search: SearchConfig,
    pub max_tool_calls: usize,
    pub max_url_reads: usize,
    pub fetch_timeout: Duration,
    pub fetch_max_bytes: usize,
    pub search_cache: crate::cache::SearchCacheConfig,
    pub content_cache: crate::cache::ContentCacheConfig,
    pub url_error_cache: crate::cache::UrlErrorCacheConfig,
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

        if file.agent.max_tool_calls == 0 {
            return Err(AgentError::Config(format!(
                "`agent.max_tool_calls` must be greater than zero in `{}`",
                config_path.display()
            )));
        }

        if file.agent.max_url_reads == 0 {
            return Err(AgentError::Config(format!(
                "`agent.max_url_reads` must be greater than zero in `{}`",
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
        let content_cache = validate_content_cache(&file.cache.content, &config_path)?;
        let url_error_cache = validate_url_error_cache(&file.cache.url_errors, &config_path)?;
        let search = validate_search(&file.search, &config_path)?;

        let persistence_path = non_empty_option(&file.persistence.path).map(std::path::PathBuf::from);

        Ok(Self {
            openai_base_url: file.openai.base_url,
            openai_api_key: file.openai.api_key,
            openai_model: file.openai.model,
            openai_provider: OpenAiProvider::resolve(&file.openai.provider),
            persistence: PersistenceConfig {
                enabled: file.persistence.enabled,
                path: persistence_path,
            },
            search,
            max_tool_calls: file.agent.max_tool_calls,
            max_url_reads: file.agent.max_url_reads,
            fetch_timeout: Duration::from_secs(file.fetch.timeout_secs),
            fetch_max_bytes: file.fetch.max_bytes,
            search_cache,
            content_cache,
            url_error_cache,
            config_path,
        })
    }

    pub fn config_dir(&self) -> std::path::PathBuf {
        file::config_dir_for(&self.config_path)
    }

    pub fn with_overrides(
        mut self,
        model: Option<String>,
        max_tool_calls: Option<usize>,
        search_provider: Option<SearchProviderId>,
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
            self.search.providers = vec![search_provider];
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

fn validate_search(search: &file::SearchSection, config_path: &Path) -> Result<SearchConfig> {
    if search.providers.is_empty() {
        return Err(AgentError::Config(format!(
            "`search.providers` must contain at least one provider in `{}`",
            config_path.display()
        )));
    }

    let mut providers = Vec::with_capacity(search.providers.len());
    for name in &search.providers {
        providers.push(SearchProviderId::parse(name)?);
    }

    validate_searxng_provider(&search.searxng, config_path)?;
    validate_api_provider("brave", &search.brave, config_path)?;
    validate_api_provider("serp", &search.serp, config_path)?;
    validate_api_provider("serper", &search.serper, config_path)?;

    Ok(SearchConfig {
        providers,
        searxng: SearxngProviderConfig {
            host: non_empty_option(&search.searxng.host),
            startup_timeout_secs: search.searxng.startup_timeout_secs,
            max_search_results: search.searxng.max_search_results,
            max_searches: search.searxng.max_searches,
            format: SearxngResponseFormat::parse(&search.searxng.format)?,
            delay: search.searxng.delay,
        },
        brave: ApiProviderConfig {
            api_key: non_empty_option(&search.brave.api_key),
            max_search_results: search.brave.max_search_results,
            max_searches: search.brave.max_searches,
        },
        serp: ApiProviderConfig {
            api_key: non_empty_option(&search.serp.api_key),
            max_search_results: search.serp.max_search_results,
            max_searches: search.serp.max_searches,
        },
        serper: ApiProviderConfig {
            api_key: non_empty_option(&search.serper.api_key),
            max_search_results: search.serper.max_search_results,
            max_searches: search.serper.max_searches,
        },
    })
}

fn validate_searxng_provider(
    searxng: &file::SearxngProviderSection,
    config_path: &Path,
) -> Result<()> {
    if searxng.startup_timeout_secs == 0 {
        return Err(AgentError::Config(format!(
            "`search.searxng.startup_timeout_secs` must be greater than zero in `{}`",
            config_path.display()
        )));
    }

    if searxng.max_search_results == 0 {
        return Err(AgentError::Config(format!(
            "`search.searxng.max_search_results` must be greater than zero in `{}`",
            config_path.display()
        )));
    }

    if searxng.max_searches == 0 {
        return Err(AgentError::Config(format!(
            "`search.searxng.max_searches` must be greater than zero in `{}`",
            config_path.display()
        )));
    }

    Ok(())
}

fn validate_api_provider(
    name: &str,
    provider: &file::ApiProviderSection,
    config_path: &Path,
) -> Result<()> {
    if provider.max_search_results == 0 {
        return Err(AgentError::Config(format!(
            "`search.{name}.max_search_results` must be greater than zero in `{}`",
            config_path.display()
        )));
    }

    if provider.max_searches == 0 {
        return Err(AgentError::Config(format!(
            "`search.{name}.max_searches` must be greater than zero in `{}`",
            config_path.display()
        )));
    }

    Ok(())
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

fn validate_content_cache(
    cache: &file::ContentCacheSection,
    config_path: &Path,
) -> Result<crate::cache::ContentCacheConfig> {
    if cache.min_ttl_secs == 0 {
        return Err(AgentError::Config(format!(
            "`cache.content.min_ttl_secs` must be greater than zero in `{}`",
            config_path.display()
        )));
    }

    if cache.max_ttl_secs < cache.min_ttl_secs {
        return Err(AgentError::Config(format!(
            "`cache.content.max_ttl_secs` must be >= `cache.content.min_ttl_secs` in `{}`",
            config_path.display()
        )));
    }

    Ok(crate::cache::ContentCacheConfig {
        enabled: cache.enabled,
        min_ttl: Duration::from_secs(cache.min_ttl_secs),
        max_ttl: Duration::from_secs(cache.max_ttl_secs),
    })
}

fn validate_url_error_cache(
    cache: &file::UrlErrorsSection,
    config_path: &Path,
) -> Result<crate::cache::UrlErrorCacheConfig> {
    if cache.ttl_secs.default == 0 {
        return Err(AgentError::Config(format!(
            "`cache.url_errors.ttl_secs.default` must be greater than zero in `{}`",
            config_path.display()
        )));
    }

    for (code, ttl) in &cache.ttl_secs.by_code {
        if *ttl == 0 {
            return Err(AgentError::Config(format!(
                "`cache.url_errors.ttl_secs.{code}` must be greater than zero in `{}`",
                config_path.display()
            )));
        }
    }

    if cache.domains.enabled && cache.domains.error_threshold == 0 {
        return Err(AgentError::Config(format!(
            "`cache.url_errors.domains.error_threshold` must be greater than zero in `{}`",
            config_path.display()
        )));
    }

    if cache.domains.enabled && cache.domains.blacklist_ttl_secs == 0 {
        return Err(AgentError::Config(format!(
            "`cache.url_errors.domains.blacklist_ttl_secs` must be greater than zero in `{}`",
            config_path.display()
        )));
    }

    let by_code = cache
        .ttl_secs
        .by_code
        .iter()
        .map(|(k, v)| (k.clone(), Duration::from_secs(*v)))
        .collect();

    Ok(crate::cache::UrlErrorCacheConfig {
        enabled: cache.enabled,
        ttl: crate::cache::UrlErrorTtlConfig {
            default_ttl: Duration::from_secs(cache.ttl_secs.default),
            by_code,
        },
        domains: crate::cache::DomainBlacklistConfig {
            enabled: cache.domains.enabled,
            error_threshold: cache.domains.error_threshold,
            blacklist_ttl: Duration::from_secs(cache.domains.blacklist_ttl_secs),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_openai_provider() {
        assert_eq!(OpenAiProvider::resolve("openai"), OpenAiProvider::OpenAi);
        assert_eq!(OpenAiProvider::resolve("lms"), OpenAiProvider::Lms);
        assert_eq!(OpenAiProvider::resolve("LMS"), OpenAiProvider::Lms);
        assert_eq!(OpenAiProvider::resolve(""), OpenAiProvider::OpenAi);
        assert_eq!(OpenAiProvider::resolve("anthropic"), OpenAiProvider::OpenAi);
    }

    #[test]
    fn loads_lms_provider_from_config() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("config.yml");
        std::fs::write(
            &path,
            r#"
openai:
  model: test-model
  provider: lms
search:
  providers:
    - searxng
agent:
  max_tool_calls: 20
"#,
        )
        .unwrap();

        let config = Config::load_from(&path).unwrap();
        assert_eq!(config.openai_provider, OpenAiProvider::Lms);
    }

    #[test]
    fn defaults_invalid_openai_provider_to_openai() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("config.yml");
        std::fs::write(
            &path,
            r#"
openai:
  model: test-model
  provider: bogus
search:
  providers:
    - searxng
agent:
  max_tool_calls: 20
"#,
        )
        .unwrap();

        let config = Config::load_from(&path).unwrap();
        assert_eq!(config.openai_provider, OpenAiProvider::OpenAi);
    }

    #[test]
    fn parses_search_provider() {
        assert_eq!(
            SearchProviderId::parse("searxng").unwrap(),
            SearchProviderId::Searxng
        );
        assert_eq!(
            SearchProviderId::parse("brave").unwrap(),
            SearchProviderId::Brave
        );
        assert_eq!(
            SearchProviderId::parse("serp").unwrap(),
            SearchProviderId::Serp
        );
        assert_eq!(
            SearchProviderId::parse("serpapi").unwrap(),
            SearchProviderId::Serp
        );
        assert_eq!(
            SearchProviderId::parse("SERPER").unwrap(),
            SearchProviderId::Serper
        );
        assert!(SearchProviderId::parse("bing").is_err());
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
  providers:
    - serp
  serp:
    api_key: key
  serper:
    api_key: serper-key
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
                Some(SearchProviderId::Serper),
            )
            .unwrap();

        assert_eq!(config.openai_model, "cli-model");
        assert_eq!(config.max_tool_calls, 10);
        assert_eq!(config.search.providers, vec![SearchProviderId::Serper]);
    }

    #[test]
    fn search_provider_display_names() {
        assert_eq!(search_provider_display_name("searxng"), "SearXNG");
        assert_eq!(search_provider_display_name("brave"), "Brave");
        assert_eq!(SearchProviderId::Serper.display_name(), "Serper");
    }

    #[test]
    fn allows_missing_api_keys_with_searxng_in_providers() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("config.yml");
        std::fs::write(
            &path,
            r#"
openai:
  model: test-model
search:
  providers:
    - searxng
    - serp
agent:
  max_tool_calls: 20
"#,
        )
        .unwrap();

        let config = Config::load_from(&path).unwrap();
        assert_eq!(config.search.providers[0], SearchProviderId::Searxng);
        assert!(!config.search.serp.api_key.is_some());
    }

    #[test]
    fn rejects_zero_domain_blacklist_threshold() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("config.yml");
        std::fs::write(
            &path,
            r#"
openai:
  model: test-model
search:
  providers:
    - serp
  serp:
    api_key: key
cache:
  url_errors:
    domains:
      enabled: true
      error_threshold: 0
"#,
        )
        .unwrap();

        let err = Config::load_from(&path).unwrap_err().to_string();
        assert!(err.contains("cache.url_errors.domains.error_threshold"));
    }

    #[test]
    fn rejects_zero_url_error_ttl() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("config.yml");
        std::fs::write(
            &path,
            r#"
openai:
  model: test-model
search:
  providers:
    - serp
  serp:
    api_key: key
cache:
  url_errors:
    ttl_secs:
      default: 0
"#,
        )
        .unwrap();

        let err = Config::load_from(&path).unwrap_err().to_string();
        assert!(err.contains("cache.url_errors.ttl_secs.default"));
    }

    #[test]
    fn rejects_invalid_content_cache_ttl() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("config.yml");
        std::fs::write(
            &path,
            r#"
openai:
  model: test-model
search:
  providers:
    - serp
  serp:
    api_key: key
cache:
  content:
    min_ttl_secs: 3600
    max_ttl_secs: 60
"#,
        )
        .unwrap();

        let err = Config::load_from(&path).unwrap_err().to_string();
        assert!(err.contains("cache.content.max_ttl_secs"));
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
  providers:
    - serp
  serp:
    api_key: key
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

    #[test]
    fn rejects_invalid_searxng_format() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("config.yml");
        std::fs::write(
            &path,
            r#"
openai:
  model: test-model
search:
  providers:
    - searxng
  searxng:
    format: xml
"#,
        )
        .unwrap();

        let err = Config::load_from(&path).unwrap_err().to_string();
        assert!(err.contains("search.searxng.format"));
    }

    #[test]
    fn defaults_searxng_format_to_json() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("config.yml");
        std::fs::write(
            &path,
            r#"
openai:
  model: test-model
search:
  providers:
    - searxng
"#,
        )
        .unwrap();

        let config = Config::load_from(&path).unwrap();
        assert_eq!(config.search.searxng.format, SearxngResponseFormat::Json);
    }

    #[test]
    fn defaults_searxng_delay_to_one() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("config.yml");
        std::fs::write(
            &path,
            r#"
openai:
  model: test-model
search:
  providers:
    - searxng
"#,
        )
        .unwrap();

        let config = Config::load_from(&path).unwrap();
        assert_eq!(config.search.searxng.delay, 1);
    }

    #[test]
    fn limits_for_label_returns_provider_limits() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("config.yml");
        std::fs::write(
            &path,
            r#"
openai:
  model: test-model
search:
  providers:
    - searxng
  searxng:
    max_search_results: 5
    max_searches: 3
agent:
  max_tool_calls: 20
"#,
        )
        .unwrap();

        let config = Config::load_from(&path).unwrap();
        assert_eq!(config.search.limits_for_label("searxng"), (5, 3));
    }
}
