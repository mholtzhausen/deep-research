mod content;
mod search;
mod url_errors;

pub use content::{
    compute_content_ttl, content_cache_key, normalize_url, parse_content_format, ContentCache,
    ContentCacheConfig, CONTENT_CACHE_MAX_TTL_SECS, CONTENT_CACHE_MIN_TTL_SECS,
};
pub use search::{
    compute_search_ttl, format_cached_until, CachingSearchProvider, SearchCache,
    SearchCacheConfig, SEARCH_CACHE_MAX_TTL_SECS, SEARCH_CACHE_MIN_TTL_SECS,
};
pub use url_errors::{
    format_cached_domain_blacklist, format_cached_error, extract_domain, DomainBlacklistConfig,
    UrlErrorCache, UrlErrorCacheConfig, UrlErrorCode, UrlErrorTtlConfig,
    DOMAIN_BLACKLIST_DEFAULT_ERROR_THRESHOLD, DOMAIN_BLACKLIST_DEFAULT_TTL_SECS,
    URL_ERROR_DEFAULT_TTL_SECS,
};

use crate::error::{AgentError, Result};
use std::path::Path;

pub fn ensure_cache_dir(path: &Path) -> Result<()> {
    std::fs::create_dir_all(path).map_err(|e| {
        AgentError::Cache(format!(
            "failed to create cache directory `{}`: {e}",
            path.display()
        ))
    })?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::Permissions::from_mode(0o700);
        let _ = std::fs::set_permissions(path, perms);
    }

    Ok(())
}

pub fn set_private_file_permissions(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::Permissions::from_mode(0o600);
        let _ = std::fs::set_permissions(path, perms);
    }
}
