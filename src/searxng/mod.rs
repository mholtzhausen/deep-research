mod docker;
mod search;
mod standalone;

pub use docker::{
    docker_available, find_available_port, format_run_command, host_user_spec,
    remove_stale_named_container, wait_for_health, SearxngContainer, CONTAINER_NAME,
    DEFAULT_HOST_PORT_START,
};
pub use search::{SearxngQueryParams, SearxngSearch};
pub use standalone::run_standalone;

use crate::config::SearxngProviderConfig;
use crate::error::{AgentError, Result};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const BUNDLED_SETTINGS: &str = include_str!("../../assets/searxng/settings.yml");

#[derive(Debug, Clone)]
pub struct SearxngEndpoint {
    pub base_url: String,
    pub query_params: SearxngQueryParams,
}

/// Active SearXNG endpoint plus the foreground container process.
/// Keep this alive for the entire research session; dropping it stops and removes the container
/// and deletes `~/.config/deep-research/searxng`.
pub struct SearxngSession {
    pub endpoint: SearxngEndpoint,
    /// Dropped after `container` so bind mounts are released before the tree is removed.
    _data_root: EphemeralSearxngDir,
    #[allow(dead_code)]
    container: SearxngContainer,
}

/// Removes the local SearXNG config/cache tree when the session ends.
struct EphemeralSearxngDir {
    path: PathBuf,
    verbose: bool,
}

impl EphemeralSearxngDir {
    fn new(path: PathBuf, verbose: bool) -> Self {
        Self { path, verbose }
    }
}

impl Drop for EphemeralSearxngDir {
    fn drop(&mut self) {
        if self.verbose {
            eprintln!("Removing SearXNG data at {}…", self.path.display());
        }
        if let Err(e) = std::fs::remove_dir_all(&self.path) {
            if self.verbose {
                eprintln!("Failed to remove {}: {e}", self.path.display());
            } else {
                tracing::warn!(
                    "failed to remove searxng directory {}: {e}",
                    self.path.display()
                );
            }
        }
    }
}

pub fn normalize_host(host: &str) -> String {
    host.trim().trim_end_matches('/').to_string()
}

pub fn ensure_layout(config_dir: &Path, verbose: bool) -> Result<(PathBuf, PathBuf, PathBuf)> {
    let searxng_root = config_dir.join("searxng");
    let data_dir = searxng_root.join("data");
    let config_subdir = searxng_root.join("config");
    let settings_path = config_subdir.join("settings.yml");

    if verbose {
        eprintln!();
        eprintln!("── SearXNG / layout ──");
        eprintln!("Config dir: {}", config_dir.display());
        eprintln!("Data dir:   {}", data_dir.display());
        eprintln!("Config sub: {}", config_subdir.display());
        eprintln!("Settings:   {}", settings_path.display());
        if let Ok(user) = host_user_spec() {
            eprintln!("Container user: {user}");
        }
    }

    create_dir_if_missing(&searxng_root, 0o755)?;
    create_dir_if_missing(&data_dir, 0o755)?;
    create_dir_if_missing(&config_subdir, 0o755)?;
    ensure_writable(&data_dir)?;
    ensure_writable(&config_subdir)?;

    if settings_path.is_file() {
        std::fs::read_to_string(&settings_path).map_err(|e| {
            AgentError::Config(format!(
                "searxng settings at `{}` exist but are not readable: {e}",
                settings_path.display()
            ))
        })?;
        if verbose {
            eprintln!("Using existing settings at {}", settings_path.display());
        }
    } else {
        std::fs::write(&settings_path, BUNDLED_SETTINGS).map_err(|e| {
            AgentError::Config(format!(
                "failed to write searxng settings to `{}`: {e}",
                settings_path.display()
            ))
        })?;
        set_file_mode(&settings_path, 0o644);
        if verbose {
            eprintln!("Wrote bundled settings to {}", settings_path.display());
        }
    }

    Ok((data_dir, config_subdir, settings_path))
}

fn create_dir_if_missing(dir: &Path, mode: u32) -> Result<()> {
    if dir.is_dir() {
        return Ok(());
    }
    match std::fs::create_dir_all(dir) {
        Ok(()) => {
            set_file_mode(dir, mode);
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            Err(AgentError::Config(permission_hint(dir, "create")))
        }
        Err(e) => Err(AgentError::Config(format!(
            "failed to create searxng directory `{}`: {e}",
            dir.display()
        ))),
    }
}

fn ensure_writable(dir: &Path) -> Result<()> {
    if !dir.is_dir() {
        return Err(AgentError::Config(format!(
            "searxng directory `{}` does not exist",
            dir.display()
        )));
    }
    let probe = dir.join(".write_probe");
    match std::fs::write(&probe, b"ok") {
        Ok(()) => {
            let _ = std::fs::remove_file(probe);
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            Err(AgentError::Config(permission_hint(dir, "write to")))
        }
        Err(e) => Err(AgentError::Config(format!(
            "directory `{}` is not usable: {e}",
            dir.display()
        ))),
    }
}

fn permission_hint(dir: &Path, verb: &str) -> String {
    let root = dir
        .ancestors()
        .find(|p| p.file_name().map(|n| n == "searxng").unwrap_or(false))
        .unwrap_or(dir);
    format!(
        "permission denied trying to {verb} `{}`. This directory was likely created by a \
         previous SearXNG Docker run under a different user id. Remove it so deep-research \
         can recreate it:\n    sudo rm -rf {}\nAlternatively configure a remote \
         `search.searxng.host` or add API search providers to `search.providers`.",
        dir.display(),
        root.display()
    )
}

#[cfg(unix)]
fn set_file_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
}

#[cfg(not(unix))]
fn set_file_mode(_path: &Path, _mode: u32) {}

async fn wait_post_health_delay(delay_secs: u64, verbose: bool) {
    if delay_secs == 0 {
        return;
    }
    if verbose {
        eprintln!(
            "Waiting {delay_secs}s after SearXNG became healthy before searching…"
        );
    }
    tokio::time::sleep(Duration::from_secs(delay_secs)).await;
}

async fn start_docker_session(
    config_dir: &Path,
    searxng: &SearxngProviderConfig,
    verbose: bool,
) -> Result<SearxngSession> {
    if !docker_available() {
        return Err(AgentError::Config(
            "docker is not available; install Docker, set search.searxng.host, or use an API search provider".into(),
        ));
    }

    let (data_dir, config_subdir, settings_path) = ensure_layout(config_dir, verbose)?;
    let settings_contents = std::fs::read_to_string(&settings_path).map_err(|e| {
        AgentError::Config(format!(
            "failed to read searxng settings at `{}`: {e}",
            settings_path.display()
        ))
    })?;
    let query_params = SearxngQueryParams::from_settings_yaml(&settings_contents);

    let port = find_available_port(DEFAULT_HOST_PORT_START)?;
    if verbose {
        eprintln!("Selected host port: {port}");
    }

    let container = SearxngContainer::start(port, &data_dir, &config_subdir, verbose)?;
    let base_url = format!("http://127.0.0.1:{port}");
    let ready = wait_for_health(
        &base_url,
        Duration::from_secs(searxng.startup_timeout_secs),
        verbose,
    )
    .await;

    if ready {
        wait_post_health_delay(searxng.delay, verbose).await;
        return Ok(SearxngSession {
            endpoint: SearxngEndpoint {
                base_url,
                query_params,
            },
            _data_root: EphemeralSearxngDir::new(config_dir.join("searxng"), verbose),
            container,
        });
    }

    Err(AgentError::Config(format!(
        "searxng did not become ready within {}s",
        searxng.startup_timeout_secs
    )))
}

pub async fn connect_remote_host(
    host: &str,
    searxng: &SearxngProviderConfig,
    verbose: bool,
) -> Result<SearxngEndpoint> {
    let base_url = normalize_host(host);
    if verbose {
        eprintln!("Connecting to remote SearXNG at {base_url}…");
    }

    let ready = wait_for_health(
        &base_url,
        Duration::from_secs(searxng.startup_timeout_secs),
        verbose,
    )
    .await;

    if !ready {
        return Err(AgentError::Config(format!(
            "remote searxng at `{base_url}` did not become ready within {}s",
            searxng.startup_timeout_secs
        )));
    }

    Ok(SearxngEndpoint {
        base_url,
        query_params: SearxngQueryParams::default(),
    })
}

pub async fn start_standalone_session(
    config_dir: &Path,
    searxng: &SearxngProviderConfig,
    verbose: bool,
) -> Result<SearxngSession> {
    if verbose {
        eprintln!("Starting SearXNG…");
    }
    start_docker_session(config_dir, searxng, verbose).await
}

pub async fn try_start_docker_session(
    config_dir: &Path,
    searxng: &SearxngProviderConfig,
    verbose: bool,
) -> Result<Option<SearxngSession>> {
    if verbose {
        eprintln!("Starting local SearXNG via Docker…");
    }

    match start_docker_session(config_dir, searxng, verbose).await {
        Ok(session) => {
            if verbose {
                eprintln!(
                    "SearXNG search API: {}/search?format={}",
                    session.endpoint.base_url,
                    searxng.format.as_str()
                );
            }
            Ok(Some(session))
        }
        Err(e) => {
            if verbose {
                eprintln!("SearXNG setup failed: {e}");
            } else {
                tracing::warn!(
                    "searxng docker setup failed; trying next search provider: {e}"
                );
            }
            Ok(None)
        }
    }
}

pub fn build_searxng_provider(
    endpoint: &SearxngEndpoint,
    searxng: &SearxngProviderConfig,
) -> Arc<dyn crate::tools::SearchProvider> {
    Arc::new(SearxngSearch::new(
        endpoint.base_url.clone(),
        endpoint.query_params.clone(),
        searxng.max_search_results,
        searxng.format,
    ))
}
