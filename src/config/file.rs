use crate::config::defaults::DEFAULT_CONFIG_TEMPLATE;
use crate::error::{AgentError, Result};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Deserialize)]
pub struct FileConfig {
    #[serde(default)]
    pub openai: OpenAiSection,
    #[serde(default)]
    pub persistence: PersistenceSection,
    #[serde(default)]
    pub search: SearchSection,
    #[serde(default)]
    pub agent: AgentSection,
    #[serde(default)]
    pub fetch: FetchSection,
    #[serde(default)]
    pub cache: CacheSection,
}

#[derive(Debug, Deserialize)]
pub struct PersistenceSection {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub path: String,
}

#[derive(Debug, Deserialize)]
pub struct OpenAiSection {
    #[serde(default = "default_openai_base_url")]
    pub base_url: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub model: String,
    #[serde(default = "default_openai_provider")]
    pub provider: String,
}

#[derive(Debug, Deserialize)]
pub struct SearchSection {
    #[serde(default = "default_search_providers")]
    pub providers: Vec<String>,
    #[serde(default)]
    pub searxng: SearxngProviderSection,
    #[serde(default)]
    pub brave: ApiProviderSection,
    #[serde(default)]
    pub serp: ApiProviderSection,
    #[serde(default)]
    pub serper: ApiProviderSection,
}

#[derive(Debug, Deserialize)]
pub struct SearxngProviderSection {
    #[serde(default)]
    pub host: String,
    #[serde(default = "default_searxng_startup_timeout_secs")]
    pub startup_timeout_secs: u64,
    #[serde(default = "default_max_search_results")]
    pub max_search_results: usize,
    #[serde(default = "default_max_searches")]
    pub max_searches: usize,
    #[serde(default = "default_searxng_format")]
    pub format: String,
    #[serde(default = "default_searxng_delay")]
    pub delay: u64,
}

#[derive(Debug, Deserialize)]
pub struct ApiProviderSection {
    #[serde(default)]
    pub api_key: String,
    #[serde(default = "default_max_search_results")]
    pub max_search_results: usize,
    #[serde(default = "default_max_searches")]
    pub max_searches: usize,
}

#[derive(Debug, Deserialize)]
pub struct AgentSection {
    #[serde(default = "default_max_tool_calls")]
    pub max_tool_calls: usize,
    #[serde(default = "default_max_url_reads")]
    pub max_url_reads: usize,
}

#[derive(Debug, Deserialize)]
pub struct FetchSection {
    #[serde(default = "default_fetch_timeout_secs")]
    pub timeout_secs: u64,
    #[serde(default = "default_fetch_max_bytes")]
    pub max_bytes: usize,
}

#[derive(Debug, Deserialize)]
pub struct CacheSection {
    #[serde(default)]
    pub search: SearchCacheSection,
    #[serde(default)]
    pub content: ContentCacheSection,
    #[serde(default)]
    pub url_errors: UrlErrorsSection,
}

#[derive(Debug, Deserialize)]
pub struct SearchCacheSection {
    #[serde(default = "default_search_cache_enabled")]
    pub enabled: bool,
    #[serde(default = "default_search_cache_min_ttl_secs")]
    pub min_ttl_secs: u64,
    #[serde(default = "default_search_cache_max_ttl_secs")]
    pub max_ttl_secs: u64,
}

#[derive(Debug, Deserialize)]
pub struct ContentCacheSection {
    #[serde(default = "default_content_cache_enabled")]
    pub enabled: bool,
    #[serde(default = "default_content_cache_min_ttl_secs")]
    pub min_ttl_secs: u64,
    #[serde(default = "default_content_cache_max_ttl_secs")]
    pub max_ttl_secs: u64,
}

#[derive(Debug, Deserialize)]
pub struct UrlErrorsSection {
    #[serde(default = "default_url_errors_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub ttl_secs: UrlErrorTtlSection,
    #[serde(default)]
    pub domains: DomainBlacklistSection,
}

#[derive(Debug, Deserialize)]
pub struct DomainBlacklistSection {
    #[serde(default = "default_domain_blacklist_enabled")]
    pub enabled: bool,
    #[serde(default = "default_domain_blacklist_error_threshold")]
    pub error_threshold: usize,
    #[serde(default = "default_domain_blacklist_ttl_secs")]
    pub blacklist_ttl_secs: u64,
}

#[derive(Debug, Deserialize)]
pub struct UrlErrorTtlSection {
    #[serde(default = "default_url_error_ttl_secs")]
    pub default: u64,
    #[serde(flatten)]
    pub by_code: HashMap<String, u64>,
}

impl Default for PersistenceSection {
    fn default() -> Self {
        Self {
            enabled: false,
            path: String::new(),
        }
    }
}

impl Default for OpenAiSection {
    fn default() -> Self {
        Self {
            base_url: default_openai_base_url(),
            api_key: String::new(),
            model: String::new(),
            provider: default_openai_provider(),
        }
    }
}

impl Default for SearchSection {
    fn default() -> Self {
        Self {
            providers: default_search_providers(),
            searxng: SearxngProviderSection::default(),
            brave: ApiProviderSection::default(),
            serp: ApiProviderSection::default(),
            serper: ApiProviderSection::default(),
        }
    }
}

impl Default for SearxngProviderSection {
    fn default() -> Self {
        Self {
            host: String::new(),
            startup_timeout_secs: default_searxng_startup_timeout_secs(),
            max_search_results: default_max_search_results(),
            max_searches: default_max_searches(),
            format: default_searxng_format(),
            delay: default_searxng_delay(),
        }
    }
}

impl Default for ApiProviderSection {
    fn default() -> Self {
        Self {
            api_key: String::new(),
            max_search_results: default_max_search_results(),
            max_searches: default_max_searches(),
        }
    }
}

impl Default for AgentSection {
    fn default() -> Self {
        Self {
            max_tool_calls: default_max_tool_calls(),
            max_url_reads: default_max_url_reads(),
        }
    }
}

impl Default for FetchSection {
    fn default() -> Self {
        Self {
            timeout_secs: default_fetch_timeout_secs(),
            max_bytes: default_fetch_max_bytes(),
        }
    }
}

impl Default for SearchCacheSection {
    fn default() -> Self {
        Self {
            enabled: default_search_cache_enabled(),
            min_ttl_secs: default_search_cache_min_ttl_secs(),
            max_ttl_secs: default_search_cache_max_ttl_secs(),
        }
    }
}

impl Default for ContentCacheSection {
    fn default() -> Self {
        Self {
            enabled: default_content_cache_enabled(),
            min_ttl_secs: default_content_cache_min_ttl_secs(),
            max_ttl_secs: default_content_cache_max_ttl_secs(),
        }
    }
}

impl Default for UrlErrorTtlSection {
    fn default() -> Self {
        Self {
            default: default_url_error_ttl_secs(),
            by_code: default_url_error_ttl_by_code(),
        }
    }
}

impl Default for UrlErrorsSection {
    fn default() -> Self {
        Self {
            enabled: default_url_errors_enabled(),
            ttl_secs: UrlErrorTtlSection::default(),
            domains: DomainBlacklistSection::default(),
        }
    }
}

impl Default for DomainBlacklistSection {
    fn default() -> Self {
        Self {
            enabled: default_domain_blacklist_enabled(),
            error_threshold: default_domain_blacklist_error_threshold(),
            blacklist_ttl_secs: default_domain_blacklist_ttl_secs(),
        }
    }
}

impl Default for CacheSection {
    fn default() -> Self {
        Self {
            search: SearchCacheSection::default(),
            content: ContentCacheSection::default(),
            url_errors: UrlErrorsSection::default(),
        }
    }
}

impl Default for FileConfig {
    fn default() -> Self {
        Self {
            openai: OpenAiSection::default(),
            persistence: PersistenceSection::default(),
            search: SearchSection::default(),
            agent: AgentSection::default(),
            fetch: FetchSection::default(),
            cache: CacheSection::default(),
        }
    }
}

fn default_openai_base_url() -> String {
    "http://localhost:1234/v1".to_string()
}

fn default_openai_provider() -> String {
    "openai".to_string()
}

fn default_search_providers() -> Vec<String> {
    vec!["searxng".to_string(), "serp".to_string()]
}

fn default_searxng_startup_timeout_secs() -> u64 {
    30
}

fn default_searxng_format() -> String {
    "json".to_string()
}

fn default_searxng_delay() -> u64 {
    1
}

fn default_max_search_results() -> usize {
    10
}

fn default_max_searches() -> usize {
    10
}

fn default_max_tool_calls() -> usize {
    20
}

fn default_max_url_reads() -> usize {
    20
}

fn default_fetch_timeout_secs() -> u64 {
    30
}

fn default_fetch_max_bytes() -> usize {
    2_000_000
}

fn default_search_cache_enabled() -> bool {
    true
}

fn default_search_cache_min_ttl_secs() -> u64 {
    900
}

fn default_search_cache_max_ttl_secs() -> u64 {
    86_400
}

fn default_content_cache_enabled() -> bool {
    true
}

fn default_content_cache_min_ttl_secs() -> u64 {
    crate::cache::CONTENT_CACHE_MIN_TTL_SECS
}

fn default_content_cache_max_ttl_secs() -> u64 {
    crate::cache::CONTENT_CACHE_MAX_TTL_SECS
}

fn default_url_errors_enabled() -> bool {
    true
}

fn default_url_error_ttl_secs() -> u64 {
    crate::cache::URL_ERROR_DEFAULT_TTL_SECS
}

fn default_url_error_ttl_by_code() -> HashMap<String, u64> {
    [
        ("404", 86_400),
        ("403", 604_800),
        ("429", 7_200),
        ("4xx", 21_600),
        ("5xx", 900),
        ("timeout", 1_800),
        ("connection", 600),
        ("oversize", 3_600),
        ("extraction", 3_600),
        ("validation", 604_800),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect()
}

fn default_domain_blacklist_enabled() -> bool {
    true
}

fn default_domain_blacklist_error_threshold() -> usize {
    crate::cache::DOMAIN_BLACKLIST_DEFAULT_ERROR_THRESHOLD
}

fn default_domain_blacklist_ttl_secs() -> u64 {
    crate::cache::DOMAIN_BLACKLIST_DEFAULT_TTL_SECS
}

pub fn default_config_path() -> Result<PathBuf> {
    let config_dir = dirs::config_dir().ok_or_else(|| {
        AgentError::Config("could not resolve user config directory".to_string())
    })?;
    Ok(config_dir.join("deep-research").join("config.yml"))
}

pub fn config_dir_for(path: &Path) -> PathBuf {
    path.parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn ensure_config_exists(path: &Path) -> Result<()> {
    if path.is_file() {
        return Ok(());
    }

    let dir = config_dir_for(path);
    std::fs::create_dir_all(&dir).map_err(|e| {
        AgentError::Config(format!(
            "failed to create config directory `{}`: {e}",
            dir.display()
        ))
    })?;

    std::fs::write(path, DEFAULT_CONFIG_TEMPLATE).map_err(|e| {
        AgentError::Config(format!(
            "failed to write default config to `{}`: {e}",
            path.display()
        ))
    })?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::Permissions::from_mode(0o600);
        let _ = std::fs::set_permissions(path, perms);
    }

    Ok(())
}

pub fn read_file_config(path: &Path) -> Result<FileConfig> {
    ensure_config_exists(path)?;

    let contents = std::fs::read_to_string(path).map_err(|e| {
        AgentError::Config(format!("failed to read config `{}`: {e}", path.display()))
    })?;

    serde_yaml::from_str(&contents).map_err(|e| {
        AgentError::Config(format!("failed to parse config `{}`: {e}", path.display()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, SearchProviderId};
    use tempfile::TempDir;

    fn write_config(dir: &TempDir, contents: &str) -> PathBuf {
        let path = dir.path().join("config.yml");
        std::fs::write(&path, contents).unwrap();
        path
    }

    #[test]
    fn bootstraps_missing_config() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("config.yml");

        ensure_config_exists(&path).unwrap();

        assert!(path.is_file());
        let contents = std::fs::read_to_string(&path).unwrap();
        assert!(contents.contains("openai:"));
        assert!(contents.contains("search:"));
    }

    #[test]
    fn loads_valid_yaml() {
        let dir = TempDir::new().unwrap();
        let path = write_config(
            &dir,
            r#"
openai:
  base_url: http://example.com/v1
  api_key: test-key
  model: test-model
search:
  providers:
    - serper
  serper:
    api_key: serper-key
agent:
  max_tool_calls: 15
fetch:
  timeout_secs: 45
  max_bytes: 1000000
"#,
        );

        let config = Config::load_from(&path).unwrap();

        assert_eq!(config.openai_base_url, "http://example.com/v1");
        assert_eq!(config.openai_api_key, "test-key");
        assert_eq!(config.openai_model, "test-model");
        assert_eq!(config.search.providers, vec![SearchProviderId::Serper]);
        assert_eq!(config.search.serper.api_key.as_deref(), Some("serper-key"));
        assert_eq!(config.max_tool_calls, 15);
        assert_eq!(config.fetch_timeout, std::time::Duration::from_secs(45));
        assert_eq!(config.fetch_max_bytes, 1_000_000);
    }

    #[test]
    fn rejects_empty_model() {
        let dir = TempDir::new().unwrap();
        let path = write_config(
            &dir,
            r#"
openai:
  model: ""
search:
  providers:
    - serp
  serp:
    api_key: key
"#,
        );

        let err = Config::load_from(&path).unwrap_err().to_string();
        assert!(err.contains("openai.model"));
        assert!(err.contains(path.display().to_string().as_str()));
    }

    #[test]
    fn rejects_empty_providers_list() {
        let dir = TempDir::new().unwrap();
        let path = write_config(
            &dir,
            r#"
openai:
  model: test-model
search:
  providers: []
"#,
        );

        let err = Config::load_from(&path).unwrap_err().to_string();
        assert!(err.contains("search.providers"));
    }

    #[test]
    fn cli_overrides_win() {
        let dir = TempDir::new().unwrap();
        let path = write_config(
            &dir,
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
        );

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
}
