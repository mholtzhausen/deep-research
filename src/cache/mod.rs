mod search;

pub use search::{
    compute_search_ttl, format_cached_until, CachingSearchProvider, SearchCache,
    SearchCacheConfig, SEARCH_CACHE_MAX_TTL_SECS, SEARCH_CACHE_MIN_TTL_SECS,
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
