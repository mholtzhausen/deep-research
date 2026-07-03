use crate::cache::{ensure_cache_dir, set_private_file_permissions};
use crate::error::{AgentError, Result};
use crate::tools::{SearchHit, SearchProvider, SearchResponse};
use async_trait::async_trait;
use rusqlite::{params, Connection};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const SEARCH_CACHE_MIN_TTL_SECS: u64 = 900;
pub const SEARCH_CACHE_MAX_TTL_SECS: u64 = 86_400;

#[derive(Debug, Clone)]
pub struct SearchCacheConfig {
    pub enabled: bool,
    pub min_ttl: Duration,
    pub max_ttl: Duration,
}

const TIME_SENSITIVE_KEYWORDS: &[&str] = &[
    "latest", "today", "now", "current", "breaking", "news",
];

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS search_cache (
    cache_key   TEXT PRIMARY KEY,
    provider    TEXT NOT NULL,
    query       TEXT NOT NULL,
    limit_n     INTEGER NOT NULL,
    hits_json   TEXT NOT NULL,
    cached_at   INTEGER NOT NULL,
    ttl_secs    INTEGER NOT NULL
);
"#;

pub fn compute_search_ttl(
    query: &str,
    hits: &[SearchHit],
    limit: usize,
    min_ttl: Duration,
    max_ttl: Duration,
) -> Duration {
    let min_secs = min_ttl.as_secs();
    let max_secs = max_ttl.as_secs();
    if min_secs >= max_secs {
        return Duration::from_secs(min_secs);
    }

    let coverage = hits.len() as f64 / limit.max(1) as f64;
    let mut factor = coverage.clamp(0.0, 1.0);

    if is_time_sensitive_query(query) {
        factor *= 0.25;
    }

    let range = (max_secs - min_secs) as f64;
    let secs = min_secs + (range * factor) as u64;
    Duration::from_secs(secs.clamp(min_secs, max_secs))
}

fn is_time_sensitive_query(query: &str) -> bool {
    let lower = query.to_ascii_lowercase();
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

fn chrono_year() -> u32 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| {
            let secs = d.as_secs();
            // Approximate year from Unix epoch; good enough for freshness heuristics.
            1970 + (secs / 31_557_600) as u32
        })
        .unwrap_or(2026)
}

pub fn normalize_query(query: &str) -> String {
    query
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

pub fn cache_key(provider: &str, query: &str, limit: usize) -> String {
    format!("{provider}:{}:{limit}", normalize_query(query))
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub struct SearchCache {
    conn: Mutex<Connection>,
}

impl SearchCache {
    pub fn open(db_path: &Path) -> Result<Self> {
        if let Some(parent) = db_path.parent() {
            ensure_cache_dir(parent)?;
        }

        let conn = Connection::open(db_path).map_err(|e| {
            AgentError::Cache(format!(
                "failed to open search cache `{}`: {e}",
                db_path.display()
            ))
        })?;
        conn.execute_batch(SCHEMA).map_err(|e| {
            AgentError::Cache(format!("failed to initialize search cache schema: {e}"))
        })?;
        set_private_file_permissions(db_path);

        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn open_at_config_dir(config_dir: &Path) -> Result<Self> {
        let db_path = config_dir.join("cache").join("search.db");
        Self::open(&db_path)
    }

    /// Returns hits and the entry expiry as a Unix timestamp (seconds).
    pub fn get(&self, key: &str) -> Option<(Vec<SearchHit>, u64)> {
        let now = unix_now_secs();
        let conn = match self.conn.lock() {
            Ok(conn) => conn,
            Err(_) => return None,
        };

        let row: rusqlite::Result<(String, i64, i64)> = conn.query_row(
            "SELECT hits_json, cached_at, ttl_secs FROM search_cache WHERE cache_key = ?1",
            params![key],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        );

        match row {
            Ok((hits_json, cached_at, ttl_secs)) => {
                let cached_at = cached_at.max(0) as u64;
                let ttl_secs = ttl_secs.max(0) as u64;
                if now.saturating_sub(cached_at) >= ttl_secs {
                    let _ = conn.execute(
                        "DELETE FROM search_cache WHERE cache_key = ?1",
                        params![key],
                    );
                    return None;
                }

                let expires_at = cached_at.saturating_add(ttl_secs);

                match serde_json::from_str(&hits_json) {
                    Ok(hits) => Some((hits, expires_at)),
                    Err(e) => {
                        tracing::warn!("search cache: corrupt entry for `{key}`: {e}");
                        let _ = conn.execute(
                            "DELETE FROM search_cache WHERE cache_key = ?1",
                            params![key],
                        );
                        None
                    }
                }
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => None,
            Err(e) => {
                tracing::warn!("search cache: read failed for `{key}`: {e}");
                None
            }
        }
    }

    pub fn put(
        &self,
        key: &str,
        provider: &str,
        query: &str,
        limit: usize,
        hits: &[SearchHit],
        ttl: Duration,
    ) {
        let hits_json = match serde_json::to_string(hits) {
            Ok(json) => json,
            Err(e) => {
                tracing::warn!("search cache: failed to serialize hits: {e}");
                return;
            }
        };

        let now = unix_now_secs() as i64;
        let ttl_secs = ttl.as_secs().min(i64::MAX as u64) as i64;
        let limit_n = limit.min(i64::MAX as usize) as i64;

        let conn = match self.conn.lock() {
            Ok(conn) => conn,
            Err(_) => {
                tracing::warn!("search cache: mutex poisoned on write");
                return;
            }
        };

        if let Err(e) = conn.execute(
            r#"
            INSERT INTO search_cache (cache_key, provider, query, limit_n, hits_json, cached_at, ttl_secs)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            ON CONFLICT(cache_key) DO UPDATE SET
                provider = excluded.provider,
                query = excluded.query,
                limit_n = excluded.limit_n,
                hits_json = excluded.hits_json,
                cached_at = excluded.cached_at,
                ttl_secs = excluded.ttl_secs
            "#,
            params![key, provider, query, limit_n, hits_json, now, ttl_secs],
        ) {
            tracing::warn!("search cache: write failed for `{key}`: {e}");
            return;
        }

        let _ = conn.execute(
            "DELETE FROM search_cache WHERE cached_at + ttl_secs < ?1",
            params![now],
        );
    }

    /// Returns deduplicated URLs from non-expired cache entries whose stored query
    /// contains any of the given keywords (case-insensitive substring match).
    pub fn find_urls_by_keywords(&self, keywords: &[&str]) -> Vec<String> {
        let normalized_keywords: Vec<String> = keywords
            .iter()
            .map(|keyword| normalize_query(keyword))
            .filter(|keyword| !keyword.is_empty())
            .collect();

        if normalized_keywords.is_empty() {
            return Vec::new();
        }

        let now = unix_now_secs();
        let conn = match self.conn.lock() {
            Ok(conn) => conn,
            Err(_) => {
                tracing::warn!("search cache: mutex poisoned on keyword lookup");
                return Vec::new();
            }
        };

        let mut stmt = match conn.prepare(
            "SELECT query, hits_json, cached_at, ttl_secs FROM search_cache",
        ) {
            Ok(stmt) => stmt,
            Err(e) => {
                tracing::warn!("search cache: keyword lookup prepare failed: {e}");
                return Vec::new();
            }
        };

        let rows = match stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
            ))
        }) {
            Ok(rows) => rows,
            Err(e) => {
                tracing::warn!("search cache: keyword lookup query failed: {e}");
                return Vec::new();
            }
        };

        let mut urls = Vec::new();
        let mut seen = std::collections::HashSet::new();

        for row in rows.flatten() {
            let (query, hits_json, cached_at, ttl_secs) = row;
            let cached_at = cached_at.max(0) as u64;
            let ttl_secs = ttl_secs.max(0) as u64;
            if now.saturating_sub(cached_at) >= ttl_secs {
                continue;
            }

            let normalized_query = normalize_query(&query);
            if !normalized_keywords
                .iter()
                .any(|keyword| normalized_query.contains(keyword.as_str()))
            {
                continue;
            }

            let hits = match serde_json::from_str::<Vec<SearchHit>>(&hits_json) {
                Ok(hits) => hits,
                Err(e) => {
                    tracing::warn!(
                        "search cache: corrupt hits for query `{query}` during keyword lookup: {e}"
                    );
                    continue;
                }
            };

            for hit in hits {
                if !hit.url.is_empty() && seen.insert(hit.url.clone()) {
                    urls.push(hit.url);
                }
            }
        }

        urls
    }
}

pub struct CachingSearchProvider {
    inner: Arc<dyn SearchProvider>,
    cache: Arc<SearchCache>,
    config: SearchCacheConfig,
    provider: String,
}

impl CachingSearchProvider {
    pub fn new(
        inner: Arc<dyn SearchProvider>,
        cache: Arc<SearchCache>,
        config: SearchCacheConfig,
        provider: impl Into<String>,
    ) -> Self {
        Self {
            inner,
            cache,
            config,
            provider: provider.into(),
        }
    }
}

#[async_trait]
impl SearchProvider for CachingSearchProvider {
    async fn search(&self, query: &str, limit: usize) -> Result<SearchResponse> {
        let key = cache_key(&self.provider, query, limit);

        if let Some((hits, expires_at)) = self.cache.get(&key) {
            tracing::debug!(query = %query, "search cache hit");
            return Ok(SearchResponse {
                hits,
                cached_until: Some(expires_at),
            });
        }

        let response = self.inner.search(query, limit).await?;

        // Only cache non-empty result sets. Empty responses are typically transient
        // (backend rate-limits, CAPTCHAs, or engines not yet warmed up) and caching
        // them would poison future lookups for the whole TTL window.
        if response.hits.is_empty() {
            tracing::debug!(query = %query, "skipping cache write for empty search result");
            return Ok(response);
        }

        let ttl = compute_search_ttl(
            query,
            &response.hits,
            limit,
            self.config.min_ttl,
            self.config.max_ttl,
        );
        self.cache.put(
            &key,
            &self.provider,
            query,
            limit,
            &response.hits,
            ttl,
        );
        Ok(response)
    }
}

/// Formats a Unix expiry timestamp as an ISO-8601 UTC date-time for display.
pub fn format_cached_until(expires_at_unix: u64) -> String {
    chrono::DateTime::from_timestamp(expires_at_unix as i64, 0)
        .map(|dt| dt.format("%Y-%m-%dT%H:%M:%SZ").to_string())
        .unwrap_or_else(|| "unknown".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tempfile::TempDir;

    fn sample_hits(count: usize) -> Vec<SearchHit> {
        (0..count)
            .map(|i| SearchHit {
                title: format!("Title {i}"),
                url: format!("https://example.com/{i}"),
                snippet: format!("Snippet {i}"),
            })
            .collect()
    }

    #[test]
    fn normalize_query_collapses_whitespace_and_lowercases() {
        assert_eq!(normalize_query("  Rust   Async  "), "rust async");
    }

    #[test]
    fn compute_ttl_uses_min_for_empty_results() {
        let ttl = compute_search_ttl(
            "rust ownership",
            &[],
            5,
            Duration::from_secs(900),
            Duration::from_secs(86_400),
        );
        assert_eq!(ttl, Duration::from_secs(900));
    }

    #[test]
    fn compute_ttl_uses_max_for_full_stable_results() {
        let hits = sample_hits(5);
        let ttl = compute_search_ttl(
            "rust ownership",
            &hits,
            5,
            Duration::from_secs(900),
            Duration::from_secs(86_400),
        );
        assert_eq!(ttl, Duration::from_secs(86_400));
    }

    #[test]
    fn compute_ttl_penalizes_time_sensitive_queries() {
        let hits = sample_hits(5);
        let ttl = compute_search_ttl(
            "latest rust news 2026",
            &hits,
            5,
            Duration::from_secs(900),
            Duration::from_secs(86_400),
        );
        // factor = 1.0 * 0.25 => 25% of range above min
        let expected = 900 + ((86_400 - 900) as f64 * 0.25) as u64;
        assert_eq!(ttl, Duration::from_secs(expected));
    }

    #[test]
    fn cache_round_trip() {
        let dir = TempDir::new().unwrap();
        let db_path = dir.path().join("search.db");
        let cache = SearchCache::open(&db_path).unwrap();
        let hits = sample_hits(2);
        let key = cache_key("serp", "rust async", 5);
        let ttl = Duration::from_secs(3600);

        cache.put(&key, "serp", "rust async", 5, &hits, ttl);
        let (cached, _) = cache.get(&key).expect("expected cache hit");
        assert_eq!(cached, hits);
    }

    #[test]
    fn cache_expires_after_ttl() {
        let dir = TempDir::new().unwrap();
        let db_path = dir.path().join("search.db");
        let cache = SearchCache::open(&db_path).unwrap();
        let hits = sample_hits(1);
        let key = cache_key("serp", "expiry test", 5);

        {
            let conn = cache.conn.lock().unwrap();
            let past = (unix_now_secs().saturating_sub(10)) as i64;
            conn.execute(
                r#"
                INSERT INTO search_cache (cache_key, provider, query, limit_n, hits_json, cached_at, ttl_secs)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                "#,
                params![
                    key,
                    "serp",
                    "expiry test",
                    5,
                    serde_json::to_string(&hits).unwrap(),
                    past,
                    5_i64,
                ],
            )
            .unwrap();
        }

        assert!(cache.get(&key).is_none());
    }

    #[test]
    fn find_urls_by_keywords_matches_substrings_and_dedupes() {
        let dir = TempDir::new().unwrap();
        let cache = SearchCache::open(&dir.path().join("search.db")).unwrap();
        let hits = sample_hits(2);
        cache.put(
            &cache_key("serp", "rust async guide", 5),
            "serp",
            "rust async guide",
            5,
            &hits,
            Duration::from_secs(3600),
        );
        cache.put(
            &cache_key("serp", "python typing", 5),
            "serp",
            "python typing",
            5,
            &[SearchHit {
                title: "Typing".into(),
                url: "https://example.com/python".into(),
                snippet: "typing".into(),
            }],
            Duration::from_secs(3600),
        );

        let urls = cache.find_urls_by_keywords(&["async"]);
        assert_eq!(urls.len(), 2);
        assert!(urls.contains(&"https://example.com/0".to_string()));
        assert!(urls.contains(&"https://example.com/1".to_string()));
        assert!(!urls.contains(&"https://example.com/python".to_string()));
    }

    #[test]
    fn find_urls_by_keywords_skips_expired_entries() {
        let dir = TempDir::new().unwrap();
        let cache = SearchCache::open(&dir.path().join("search.db")).unwrap();
        let hits = sample_hits(1);
        let key = cache_key("serp", "expired async", 5);

        {
            let conn = cache.conn.lock().unwrap();
            let past = (unix_now_secs().saturating_sub(10)) as i64;
            conn.execute(
                r#"
                INSERT INTO search_cache (cache_key, provider, query, limit_n, hits_json, cached_at, ttl_secs)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                "#,
                params![
                    key,
                    "serp",
                    "expired async",
                    5,
                    serde_json::to_string(&hits).unwrap(),
                    past,
                    5_i64,
                ],
            )
            .unwrap();
        }

        assert!(cache.find_urls_by_keywords(&["async"]).is_empty());
    }

    struct CountingSearch {
        calls: AtomicUsize,
        hits: Vec<SearchHit>,
    }

    #[async_trait]
    impl SearchProvider for CountingSearch {
        async fn search(&self, _query: &str, _limit: usize) -> Result<crate::tools::SearchResponse> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(crate::tools::SearchResponse {
                hits: self.hits.clone(),
                cached_until: None,
            })
        }
    }

    #[tokio::test]
    async fn caching_provider_skips_inner_on_hit() {
        let dir = TempDir::new().unwrap();
        let cache = Arc::new(SearchCache::open(&dir.path().join("search.db")).unwrap());
        let inner = Arc::new(CountingSearch {
            calls: AtomicUsize::new(0),
            hits: sample_hits(2),
        });
        let provider = CachingSearchProvider::new(
            inner.clone(),
            cache,
            SearchCacheConfig {
                enabled: true,
                min_ttl: Duration::from_secs(SEARCH_CACHE_MIN_TTL_SECS),
                max_ttl: Duration::from_secs(SEARCH_CACHE_MAX_TTL_SECS),
            },
            "serp",
        );

        let first = provider.search("rust async", 5).await.unwrap();
        let second = provider.search("rust async", 5).await.unwrap();

        assert_eq!(first.hits, second.hits);
        assert!(first.cached_until.is_none());
        assert!(second.cached_until.is_some());
        assert_eq!(inner.calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn caching_provider_does_not_cache_empty_results() {
        let dir = TempDir::new().unwrap();
        let cache = Arc::new(SearchCache::open(&dir.path().join("search.db")).unwrap());
        let inner = Arc::new(CountingSearch {
            calls: AtomicUsize::new(0),
            hits: Vec::new(),
        });
        let provider = CachingSearchProvider::new(
            inner.clone(),
            cache,
            SearchCacheConfig {
                enabled: true,
                min_ttl: Duration::from_secs(SEARCH_CACHE_MIN_TTL_SECS),
                max_ttl: Duration::from_secs(SEARCH_CACHE_MAX_TTL_SECS),
            },
            "serp",
        );

        let first = provider.search("rust async", 5).await.unwrap();
        let second = provider.search("rust async", 5).await.unwrap();

        // Empty results must never be cached, so the inner provider is hit every time
        // and no `cached_until` marker is ever returned.
        assert!(first.hits.is_empty());
        assert!(first.cached_until.is_none());
        assert!(second.cached_until.is_none());
        assert_eq!(inner.calls.load(Ordering::SeqCst), 2);
    }
}
