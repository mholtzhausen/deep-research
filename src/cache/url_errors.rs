use crate::cache::{content_cache_key, ensure_cache_dir, format_cached_until, set_private_file_permissions};
use crate::error::{AgentError, Result};
use rusqlite::{params, Connection};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Default TTL for cached URL fetch errors (1 hour).
pub const URL_ERROR_DEFAULT_TTL_SECS: u64 = 3_600;
/// Default number of domain errors before blacklisting.
pub const DOMAIN_BLACKLIST_DEFAULT_ERROR_THRESHOLD: usize = 3;
/// Default domain blacklist duration (7 days).
pub const DOMAIN_BLACKLIST_DEFAULT_TTL_SECS: u64 = 604_800;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UrlErrorCode {
    Http(u16),
    Timeout,
    Connection,
    Oversize,
    Extraction,
    Validation,
    Unknown,
}

impl UrlErrorCode {
    pub fn config_key(&self) -> String {
        match self {
            Self::Http(status) => status.to_string(),
            Self::Timeout => "timeout".to_string(),
            Self::Connection => "connection".to_string(),
            Self::Oversize => "oversize".to_string(),
            Self::Extraction => "extraction".to_string(),
            Self::Validation => "validation".to_string(),
            Self::Unknown => "unknown".to_string(),
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::Http(status) => format!("HTTP {status}"),
            Self::Timeout => "timeout".to_string(),
            Self::Connection => "connection error".to_string(),
            Self::Oversize => "response too large".to_string(),
            Self::Extraction => "content extraction failed".to_string(),
            Self::Validation => "invalid URL".to_string(),
            Self::Unknown => "fetch error".to_string(),
        }
    }

    pub fn from_http_status(status: u16) -> Self {
        Self::Http(status)
    }

    pub fn from_reqwest_error(err: &reqwest::Error) -> Self {
        if err.is_timeout() {
            return Self::Timeout;
        }
        if err.is_connect() {
            return Self::Connection;
        }
        if let Some(status) = err.status() {
            return Self::Http(status.as_u16());
        }
        Self::Unknown
    }
}

#[derive(Debug, Clone)]
pub struct UrlErrorTtlConfig {
    pub default_ttl: Duration,
    pub by_code: HashMap<String, Duration>,
}

impl UrlErrorTtlConfig {
    pub fn ttl_for(&self, code: &UrlErrorCode) -> Duration {
        let key = code.config_key();
        if let Some(ttl) = self.by_code.get(&key) {
            return *ttl;
        }

        if let UrlErrorCode::Http(status) = code {
            if (500..600).contains(status) {
                if let Some(ttl) = self.by_code.get("5xx") {
                    return *ttl;
                }
            }
            if (400..500).contains(status) {
                if let Some(ttl) = self.by_code.get("4xx") {
                    return *ttl;
                }
            }
        }

        self.default_ttl
    }
}

#[derive(Debug, Clone)]
pub struct DomainBlacklistConfig {
    pub enabled: bool,
    pub error_threshold: usize,
    pub blacklist_ttl: Duration,
}

#[derive(Debug, Clone)]
pub struct UrlErrorCacheConfig {
    pub enabled: bool,
    pub ttl: UrlErrorTtlConfig,
    pub domains: DomainBlacklistConfig,
}

#[derive(Debug, Clone)]
pub struct CachedUrlError {
    pub url: String,
    pub code: UrlErrorCode,
    pub message: String,
    pub expires_at: u64,
}

#[derive(Debug, Clone)]
pub struct CachedDomainBlacklist {
    pub domain: String,
    pub error_count: u32,
    pub expires_at: u64,
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS url_errors (
    cache_key   TEXT PRIMARY KEY,
    url         TEXT NOT NULL,
    error_kind  TEXT NOT NULL,
    error_msg   TEXT NOT NULL,
    cached_at   INTEGER NOT NULL,
    ttl_secs    INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS domain_error_counts (
    domain          TEXT PRIMARY KEY,
    error_count     INTEGER NOT NULL,
    last_error_at   INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS domain_blacklist (
    domain          TEXT PRIMARY KEY,
    error_count     INTEGER NOT NULL,
    reason          TEXT NOT NULL,
    blacklisted_at  INTEGER NOT NULL,
    ttl_secs        INTEGER NOT NULL
);
"#;

pub fn extract_domain(url: &str) -> Option<String> {
    url::Url::parse(url.trim())
        .ok()
        .and_then(|parsed| parsed.host_str().map(str::to_ascii_lowercase))
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn parse_error_kind(kind: &str) -> UrlErrorCode {
    if let Ok(status) = kind.parse::<u16>() {
        return UrlErrorCode::Http(status);
    }

    match kind {
        "timeout" => UrlErrorCode::Timeout,
        "connection" => UrlErrorCode::Connection,
        "oversize" => UrlErrorCode::Oversize,
        "extraction" => UrlErrorCode::Extraction,
        "validation" => UrlErrorCode::Validation,
        _ => UrlErrorCode::Unknown,
    }
}

pub struct UrlErrorCache {
    conn: Mutex<Connection>,
}

impl UrlErrorCache {
    pub fn open(db_path: &Path) -> Result<Self> {
        if let Some(parent) = db_path.parent() {
            ensure_cache_dir(parent)?;
        }

        let conn = Connection::open(db_path).map_err(|e| {
            AgentError::Cache(format!(
                "failed to open URL error cache `{}`: {e}",
                db_path.display()
            ))
        })?;
        conn.execute_batch(SCHEMA).map_err(|e| {
            AgentError::Cache(format!("failed to initialize URL error cache schema: {e}"))
        })?;
        set_private_file_permissions(db_path);

        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn open_at_config_dir(config_dir: &Path) -> Result<Self> {
        let db_path = config_dir.join("cache").join("urls.db");
        Self::open(&db_path)
    }

    pub fn get(&self, url: &str) -> Option<CachedUrlError> {
        let key = content_cache_key(url);
        let now = unix_now_secs();
        let conn = match self.conn.lock() {
            Ok(conn) => conn,
            Err(_) => return None,
        };

        let row: rusqlite::Result<(String, String, String, i64, i64)> = conn.query_row(
            "SELECT url, error_kind, error_msg, cached_at, ttl_secs FROM url_errors WHERE cache_key = ?1",
            params![key],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
        );

        match row {
            Ok((url, error_kind, error_msg, cached_at, ttl_secs)) => {
                let cached_at = cached_at.max(0) as u64;
                let ttl_secs = ttl_secs.max(0) as u64;
                if now.saturating_sub(cached_at) >= ttl_secs {
                    let _ = conn.execute(
                        "DELETE FROM url_errors WHERE cache_key = ?1",
                        params![key],
                    );
                    return None;
                }

                Some(CachedUrlError {
                    url,
                    code: parse_error_kind(&error_kind),
                    message: error_msg,
                    expires_at: cached_at.saturating_add(ttl_secs),
                })
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => None,
            Err(e) => {
                tracing::warn!("url error cache: read failed for `{key}`: {e}");
                None
            }
        }
    }

    pub fn put(
        &self,
        url: &str,
        code: &UrlErrorCode,
        message: &str,
        ttl: Duration,
    ) {
        let key = content_cache_key(url);
        let now = unix_now_secs() as i64;
        let ttl_secs = ttl.as_secs().min(i64::MAX as u64) as i64;
        let error_kind = code.config_key();

        let conn = match self.conn.lock() {
            Ok(conn) => conn,
            Err(_) => {
                tracing::warn!("url error cache: mutex poisoned on write");
                return;
            }
        };

        if let Err(e) = conn.execute(
            r#"
            INSERT INTO url_errors (cache_key, url, error_kind, error_msg, cached_at, ttl_secs)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(cache_key) DO UPDATE SET
                url = excluded.url,
                error_kind = excluded.error_kind,
                error_msg = excluded.error_msg,
                cached_at = excluded.cached_at,
                ttl_secs = excluded.ttl_secs
            "#,
            params![key, url, error_kind, message, now, ttl_secs],
        ) {
            tracing::warn!("url error cache: write failed for `{key}`: {e}");
            return;
        }

        let _ = conn.execute(
            "DELETE FROM url_errors WHERE cached_at + ttl_secs < ?1",
            params![now],
        );
    }

    pub fn remove(&self, url: &str) {
        let key = content_cache_key(url);
        let conn = match self.conn.lock() {
            Ok(conn) => conn,
            Err(_) => return,
        };
        let _ = conn.execute(
            "DELETE FROM url_errors WHERE cache_key = ?1",
            params![key],
        );
    }

    pub fn get_blacklisted_domain(&self, url: &str) -> Option<CachedDomainBlacklist> {
        let domain = extract_domain(url)?;
        let now = unix_now_secs();
        let conn = match self.conn.lock() {
            Ok(conn) => conn,
            Err(_) => return None,
        };

        let (error_count, blacklisted_at, ttl_secs): (i64, i64, i64) = match conn.query_row(
            "SELECT error_count, blacklisted_at, ttl_secs FROM domain_blacklist WHERE domain = ?1",
            params![domain],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ) {
            Ok(values) => values,
            Err(rusqlite::Error::QueryReturnedNoRows) => return None,
            Err(e) => {
                tracing::warn!("domain blacklist: read failed for `{domain}`: {e}");
                return None;
            }
        };

        let blacklisted_at = blacklisted_at.max(0) as u64;
        let ttl_secs = ttl_secs.max(0) as u64;
        if now.saturating_sub(blacklisted_at) >= ttl_secs {
            let _ = conn.execute(
                "DELETE FROM domain_blacklist WHERE domain = ?1",
                params![domain],
            );
            return None;
        }

        Some(CachedDomainBlacklist {
            domain,
            error_count: error_count.max(0) as u32,
            expires_at: blacklisted_at.saturating_add(ttl_secs),
        })
    }

    pub fn record_domain_error(
        &self,
        url: &str,
        config: &DomainBlacklistConfig,
    ) -> Option<CachedDomainBlacklist> {
        if !config.enabled {
            return None;
        }

        let domain = extract_domain(url)?;
        let now = unix_now_secs() as i64;
        let conn = match self.conn.lock() {
            Ok(conn) => conn,
            Err(_) => return None,
        };

        let updated_count: i64 = conn
            .query_row(
                r#"
                INSERT INTO domain_error_counts (domain, error_count, last_error_at)
                VALUES (?1, 1, ?2)
                ON CONFLICT(domain) DO UPDATE SET
                    error_count = domain_error_counts.error_count + 1,
                    last_error_at = excluded.last_error_at
                RETURNING error_count
                "#,
                params![domain, now],
                |row| row.get(0),
            )
            .unwrap_or(1);

        let threshold = config.error_threshold.min(i64::MAX as usize) as i64;
        if updated_count < threshold {
            return None;
        }

        let ttl_secs = config.blacklist_ttl.as_secs().min(i64::MAX as u64) as i64;
        let reason = format!("{updated_count} fetch error(s) on domain");

        if let Err(e) = conn.execute(
            r#"
            INSERT INTO domain_blacklist (domain, error_count, reason, blacklisted_at, ttl_secs)
            VALUES (?1, ?2, ?3, ?4, ?5)
            ON CONFLICT(domain) DO UPDATE SET
                error_count = excluded.error_count,
                reason = excluded.reason,
                blacklisted_at = excluded.blacklisted_at,
                ttl_secs = excluded.ttl_secs
            "#,
            params![domain, updated_count, reason, now, ttl_secs],
        ) {
            tracing::warn!("domain blacklist: write failed for `{domain}`: {e}");
            return None;
        }

        let _ = conn.execute(
            "DELETE FROM domain_blacklist WHERE blacklisted_at + ttl_secs < ?1",
            params![now],
        );

        Some(CachedDomainBlacklist {
            domain,
            error_count: updated_count.max(0) as u32,
            expires_at: unix_now_secs().saturating_add(ttl_secs.max(0) as u64),
        })
    }

    pub fn clear_domain(&self, url: &str) {
        let Some(domain) = extract_domain(url) else {
            return;
        };

        let conn = match self.conn.lock() {
            Ok(conn) => conn,
            Err(_) => return,
        };

        let _ = conn.execute(
            "DELETE FROM domain_error_counts WHERE domain = ?1",
            params![domain],
        );
        let _ = conn.execute(
            "DELETE FROM domain_blacklist WHERE domain = ?1",
            params![domain],
        );
    }
}

pub fn format_cached_error(error: &CachedUrlError) -> String {
    format!(
        "{} ({}) — skipping until {}",
        error.message,
        error.code.label(),
        format_cached_until(error.expires_at)
    )
}

pub fn format_cached_domain_blacklist(entry: &CachedDomainBlacklist) -> String {
    format!(
        "domain {} is blacklisted after {} fetch error(s) — skipping until {}",
        entry.domain,
        entry.error_count,
        format_cached_until(entry.expires_at)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn ttl_config(map: &[(&str, u64)]) -> UrlErrorTtlConfig {
        UrlErrorTtlConfig {
            default_ttl: Duration::from_secs(URL_ERROR_DEFAULT_TTL_SECS),
            by_code: map
                .iter()
                .map(|(k, v)| (k.to_string(), Duration::from_secs(*v)))
                .collect(),
        }
    }

    #[test]
    fn ttl_for_exact_http_code() {
        let config = ttl_config(&[("404", 86_400)]);
        assert_eq!(
            config.ttl_for(&UrlErrorCode::Http(404)),
            Duration::from_secs(86_400)
        );
    }

    #[test]
    fn ttl_for_5xx_fallback() {
        let config = ttl_config(&[("5xx", 900)]);
        assert_eq!(
            config.ttl_for(&UrlErrorCode::Http(503)),
            Duration::from_secs(900)
        );
    }

    #[test]
    fn ttl_for_named_category() {
        let config = ttl_config(&[("timeout", 1_800)]);
        assert_eq!(
            config.ttl_for(&UrlErrorCode::Timeout),
            Duration::from_secs(1_800)
        );
    }

    #[test]
    fn ttl_uses_default_when_unmapped() {
        let config = ttl_config(&[]);
        assert_eq!(
            config.ttl_for(&UrlErrorCode::Http(418)),
            Duration::from_secs(URL_ERROR_DEFAULT_TTL_SECS)
        );
    }

    #[test]
    fn cache_round_trip() {
        let dir = TempDir::new().unwrap();
        let cache = UrlErrorCache::open(&dir.path().join("urls.db")).unwrap();
        let url = "https://example.com/missing";

        cache.put(
            url,
            &UrlErrorCode::Http(404),
            "not found",
            Duration::from_secs(3600),
        );

        let cached = cache.get(url).expect("expected cached error");
        assert_eq!(cached.code, UrlErrorCode::Http(404));
        assert_eq!(cached.message, "not found");
    }

    #[test]
    fn cache_expires_after_ttl() {
        let dir = TempDir::new().unwrap();
        let cache = UrlErrorCache::open(&dir.path().join("urls.db")).unwrap();
        let url = "https://example.com/gone";
        let key = content_cache_key(url);

        {
            let conn = cache.conn.lock().unwrap();
            let past = (unix_now_secs().saturating_sub(10)) as i64;
            conn.execute(
                r#"
                INSERT INTO url_errors (cache_key, url, error_kind, error_msg, cached_at, ttl_secs)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                "#,
                params![key, url, "404", "not found", past, 5_i64],
            )
            .unwrap();
        }

        assert!(cache.get(url).is_none());
    }

    #[test]
    fn remove_clears_entry() {
        let dir = TempDir::new().unwrap();
        let cache = UrlErrorCache::open(&dir.path().join("urls.db")).unwrap();
        let url = "https://example.com/fixed";

        cache.put(
            url,
            &UrlErrorCode::Http(500),
            "server error",
            Duration::from_secs(3600),
        );
        cache.remove(url);
        assert!(cache.get(url).is_none());
    }

    fn domain_config(threshold: usize) -> DomainBlacklistConfig {
        DomainBlacklistConfig {
            enabled: true,
            error_threshold: threshold,
            blacklist_ttl: Duration::from_secs(DOMAIN_BLACKLIST_DEFAULT_TTL_SECS),
        }
    }

    #[test]
    fn extract_domain_normalizes_host() {
        assert_eq!(
            extract_domain("HTTPS://Example.COM/path"),
            Some("example.com".to_string())
        );
        assert_eq!(extract_domain("not a url"), None);
    }

    #[test]
    fn domain_blacklists_after_threshold() {
        let dir = TempDir::new().unwrap();
        let cache = UrlErrorCache::open(&dir.path().join("urls.db")).unwrap();
        let config = domain_config(3);

        assert!(cache
            .record_domain_error("https://bad.example/page1", &config)
            .is_none());
        assert!(cache
            .record_domain_error("https://bad.example/page2", &config)
            .is_none());
        let blacklisted = cache
            .record_domain_error("https://bad.example/page3", &config)
            .expect("expected blacklist");

        assert_eq!(blacklisted.domain, "bad.example");
        assert_eq!(blacklisted.error_count, 3);
        assert!(cache
            .get_blacklisted_domain("https://bad.example/other")
            .is_some());
    }

    #[test]
    fn domain_blacklist_expires_after_ttl() {
        let dir = TempDir::new().unwrap();
        let cache = UrlErrorCache::open(&dir.path().join("urls.db")).unwrap();
        let domain = "expired.example";

        {
            let conn = cache.conn.lock().unwrap();
            let past = (unix_now_secs().saturating_sub(10)) as i64;
            conn.execute(
                r#"
                INSERT INTO domain_blacklist (domain, error_count, reason, blacklisted_at, ttl_secs)
                VALUES (?1, ?2, ?3, ?4, ?5)
                "#,
                params![domain, 3_i64, "test", past, 5_i64],
            )
            .unwrap();
        }

        assert!(cache
            .get_blacklisted_domain("https://expired.example/page")
            .is_none());
    }

    #[test]
    fn clear_domain_removes_blacklist_and_counts() {
        let dir = TempDir::new().unwrap();
        let cache = UrlErrorCache::open(&dir.path().join("urls.db")).unwrap();
        let config = domain_config(2);
        let url = "https://recover.example/page";

        cache.record_domain_error(url, &config);
        cache.record_domain_error(url, &config);
        assert!(cache.get_blacklisted_domain(url).is_some());

        cache.clear_domain(url);
        assert!(cache.get_blacklisted_domain(url).is_none());

        // After clearing, the domain must reach the threshold again before re-blacklisting.
        assert!(cache.record_domain_error(url, &config).is_none());
        assert!(cache.record_domain_error(url, &config).is_some());
    }
}
