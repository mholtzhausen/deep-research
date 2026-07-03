use crate::cache::{ensure_cache_dir, set_private_file_permissions};
use crate::error::{AgentError, Result};
use rusqlite::{params, Connection};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use url::Url;

/// Minimum TTL for cached page content (1 hour).
pub const CONTENT_CACHE_MIN_TTL_SECS: u64 = 3_600;
/// Maximum TTL for cached page content (7 days).
pub const CONTENT_CACHE_MAX_TTL_SECS: u64 = 604_800;

const TIME_SENSITIVE_KEYWORDS: &[&str] = &[
    "latest",
    "today",
    "now",
    "current",
    "breaking",
    "news",
    "live",
    "update",
];

const TIME_SENSITIVE_URL_SEGMENTS: &[&str] = &["/news/", "/breaking/", "/live/"];

/// Reference character count used to score content richness for TTL scaling.
const CONTENT_RICHNESS_REFERENCE_CHARS: usize = 8_000;

#[derive(Debug, Clone)]
pub struct ContentCacheConfig {
    pub enabled: bool,
    pub min_ttl: Duration,
    pub max_ttl: Duration,
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS content_cache (
    cache_key   TEXT PRIMARY KEY,
    url         TEXT NOT NULL,
    content     TEXT NOT NULL,
    format      TEXT NOT NULL,
    cached_at   INTEGER NOT NULL,
    ttl_secs    INTEGER NOT NULL
);
"#;

pub fn compute_content_ttl(
    url: &str,
    content: &str,
    format: &str,
    min_ttl: Duration,
    max_ttl: Duration,
) -> Duration {
    let min_secs = min_ttl.as_secs();
    let max_secs = max_ttl.as_secs();
    if min_secs >= max_secs {
        return Duration::from_secs(min_secs);
    }

    let body = content_body(content);
    let richness =
        (body.chars().count() as f64 / CONTENT_RICHNESS_REFERENCE_CHARS as f64).clamp(0.0, 1.0);
    let mut factor = richness;

    if format.eq_ignore_ascii_case("PDF") {
        factor = (factor * 1.25).min(1.0);
    }

    if is_time_sensitive_url(url) || is_time_sensitive_text(body) {
        factor *= 0.25;
    }

    let range = (max_secs - min_secs) as f64;
    let secs = min_secs + (range * factor) as u64;
    Duration::from_secs(secs.clamp(min_secs, max_secs))
}

fn content_body(content: &str) -> &str {
    content
        .split_once("\n\n")
        .map(|(_, body)| body)
        .unwrap_or(content)
}

fn is_time_sensitive_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if TIME_SENSITIVE_KEYWORDS
        .iter()
        .any(|keyword| lower.contains(keyword))
    {
        return true;
    }

    let current_year = chrono_year();
    for token in lower.split(|c: char| !c.is_ascii_digit()) {
        if token.len() == 4 {
            if let Ok(year) = token.parse::<u32>() {
                if year >= current_year.saturating_sub(1) {
                    return true;
                }
            }
        }
    }

    false
}

fn is_time_sensitive_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    if TIME_SENSITIVE_KEYWORDS
        .iter()
        .any(|keyword| lower.contains(keyword))
    {
        return true;
    }

    TIME_SENSITIVE_URL_SEGMENTS
        .iter()
        .any(|segment| lower.contains(segment))
}

fn chrono_year() -> u32 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| 1970 + (d.as_secs() / 31_557_600) as u32)
        .unwrap_or(2026)
}

pub fn normalize_url(url: &str) -> String {
    match Url::parse(url.trim()) {
        Ok(mut parsed) => {
            if let Some(host) = parsed.host_str() {
                let _ = parsed.set_host(Some(&host.to_ascii_lowercase()));
            }
            parsed.set_fragment(None);
            parsed.to_string()
        }
        Err(_) => url.trim().to_ascii_lowercase(),
    }
}

pub fn content_cache_key(url: &str) -> String {
    normalize_url(url)
}

pub fn parse_content_format(content: &str) -> &str {
    content
        .lines()
        .find_map(|line| line.strip_prefix("Format: "))
        .unwrap_or("HTML")
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub struct ContentCache {
    conn: Mutex<Connection>,
}

impl ContentCache {
    pub fn open(db_path: &Path) -> Result<Self> {
        if let Some(parent) = db_path.parent() {
            ensure_cache_dir(parent)?;
        }

        let conn = Connection::open(db_path).map_err(|e| {
            AgentError::Cache(format!(
                "failed to open content cache `{}`: {e}",
                db_path.display()
            ))
        })?;
        conn.execute_batch(SCHEMA).map_err(|e| {
            AgentError::Cache(format!("failed to initialize content cache schema: {e}"))
        })?;
        set_private_file_permissions(db_path);

        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn open_at_config_dir(config_dir: &Path) -> Result<Self> {
        let db_path = config_dir.join("cache").join("content.db");
        Self::open(&db_path)
    }

    /// Returns cached content and the entry expiry as a Unix timestamp (seconds).
    pub fn get(&self, key: &str) -> Option<(String, u64)> {
        let now = unix_now_secs();
        let conn = match self.conn.lock() {
            Ok(conn) => conn,
            Err(_) => return None,
        };

        let row: rusqlite::Result<(String, i64, i64)> = conn.query_row(
            "SELECT content, cached_at, ttl_secs FROM content_cache WHERE cache_key = ?1",
            params![key],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        );

        match row {
            Ok((content, cached_at, ttl_secs)) => {
                let cached_at = cached_at.max(0) as u64;
                let ttl_secs = ttl_secs.max(0) as u64;
                if now.saturating_sub(cached_at) >= ttl_secs {
                    let _ = conn.execute(
                        "DELETE FROM content_cache WHERE cache_key = ?1",
                        params![key],
                    );
                    return None;
                }

                let expires_at = cached_at.saturating_add(ttl_secs);
                Some((content, expires_at))
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => None,
            Err(e) => {
                tracing::warn!("content cache: read failed for `{key}`: {e}");
                None
            }
        }
    }

    pub fn put(
        &self,
        key: &str,
        url: &str,
        content: &str,
        format: &str,
        ttl: Duration,
    ) {
        let now = unix_now_secs() as i64;
        let ttl_secs = ttl.as_secs().min(i64::MAX as u64) as i64;

        let conn = match self.conn.lock() {
            Ok(conn) => conn,
            Err(_) => {
                tracing::warn!("content cache: mutex poisoned on write");
                return;
            }
        };

        if let Err(e) = conn.execute(
            r#"
            INSERT INTO content_cache (cache_key, url, content, format, cached_at, ttl_secs)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(cache_key) DO UPDATE SET
                url = excluded.url,
                content = excluded.content,
                format = excluded.format,
                cached_at = excluded.cached_at,
                ttl_secs = excluded.ttl_secs
            "#,
            params![key, url, content, format, now, ttl_secs],
        ) {
            tracing::warn!("content cache: write failed for `{key}`: {e}");
            return;
        }

        let _ = conn.execute(
            "DELETE FROM content_cache WHERE cached_at + ttl_secs < ?1",
            params![now],
        );
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn sample_content(chars: usize, format: &str) -> String {
        let body = "x".repeat(chars);
        format!("Source: https://example.com/page\nFormat: {format}\n\n{body}")
    }

    #[test]
    fn normalize_url_lowercases_host_and_strips_fragment() {
        assert_eq!(
            normalize_url("HTTPS://Example.COM/path?q=1#section"),
            "https://example.com/path?q=1"
        );
    }

    #[test]
    fn compute_ttl_uses_min_for_thin_content() {
        let content = sample_content(100, "HTML");
        let ttl = compute_content_ttl(
            "https://example.com/docs",
            &content,
            "HTML",
            Duration::from_secs(CONTENT_CACHE_MIN_TTL_SECS),
            Duration::from_secs(CONTENT_CACHE_MAX_TTL_SECS),
        );
        let expected = CONTENT_CACHE_MIN_TTL_SECS
            + ((CONTENT_CACHE_MAX_TTL_SECS - CONTENT_CACHE_MIN_TTL_SECS) as f64
                * (100.0 / CONTENT_RICHNESS_REFERENCE_CHARS as f64)) as u64;
        assert_eq!(ttl, Duration::from_secs(expected));
    }

    #[test]
    fn compute_ttl_uses_max_for_rich_pdf() {
        let content = sample_content(CONTENT_RICHNESS_REFERENCE_CHARS, "PDF");
        let ttl = compute_content_ttl(
            "https://example.com/paper.pdf",
            &content,
            "PDF",
            Duration::from_secs(CONTENT_CACHE_MIN_TTL_SECS),
            Duration::from_secs(CONTENT_CACHE_MAX_TTL_SECS),
        );
        assert_eq!(ttl, Duration::from_secs(CONTENT_CACHE_MAX_TTL_SECS));
    }

    #[test]
    fn compute_ttl_penalizes_time_sensitive_urls() {
        let content = sample_content(CONTENT_RICHNESS_REFERENCE_CHARS, "HTML");
        let ttl = compute_content_ttl(
            "https://news.example.com/breaking/latest-story",
            &content,
            "HTML",
            Duration::from_secs(CONTENT_CACHE_MIN_TTL_SECS),
            Duration::from_secs(CONTENT_CACHE_MAX_TTL_SECS),
        );
        let expected = CONTENT_CACHE_MIN_TTL_SECS
            + ((CONTENT_CACHE_MAX_TTL_SECS - CONTENT_CACHE_MIN_TTL_SECS) as f64 * 0.25) as u64;
        assert_eq!(ttl, Duration::from_secs(expected));
    }

    #[test]
    fn cache_round_trip() {
        let dir = TempDir::new().unwrap();
        let cache = ContentCache::open(&dir.path().join("content.db")).unwrap();
        let content = sample_content(500, "HTML");
        let key = content_cache_key("https://example.com/page");
        let ttl = Duration::from_secs(3600);

        cache.put(&key, "https://example.com/page", &content, "HTML", ttl);
        let (cached, _) = cache.get(&key).expect("expected cache hit");
        assert_eq!(cached, content);
    }

    #[test]
    fn cache_expires_after_ttl() {
        let dir = TempDir::new().unwrap();
        let cache = ContentCache::open(&dir.path().join("content.db")).unwrap();
        let content = sample_content(100, "HTML");
        let key = content_cache_key("https://example.com/expired");

        {
            let conn = cache.conn.lock().unwrap();
            let past = (unix_now_secs().saturating_sub(10)) as i64;
            conn.execute(
                r#"
                INSERT INTO content_cache (cache_key, url, content, format, cached_at, ttl_secs)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                "#,
                params![key, "https://example.com/expired", content, "HTML", past, 5_i64],
            )
            .unwrap();
        }

        assert!(cache.get(&key).is_none());
    }
}
