use crate::error::{AgentError, Result};
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::thread::JoinHandle;
use std::time::Duration;

pub const CONTAINER_NAME: &str = "searxng-deep-research";
pub const CONTAINER_PORT: u16 = 8080;
pub const DEFAULT_HOST_PORT_START: u16 = 8888;

/// Keeps a foreground `docker run --rm` process alive for the app lifetime.
/// Dropping this handle stops the container; `--rm` removes it automatically,
/// and an explicit `docker rm -f` by name guarantees teardown even if the client
/// process is killed without the container attaching cleanly.
pub struct SearxngContainer {
    child: Option<Child>,
    log_thread: Option<JoinHandle<()>>,
    host_port: u16,
    verbose: bool,
}

impl SearxngContainer {
    pub fn host_port(&self) -> u16 {
        self.host_port
    }

    pub fn start(
        host_port: u16,
        data_dir: &Path,
        config_dir: &Path,
        verbose: bool,
    ) -> Result<Self> {
        remove_stale_named_container(verbose);

        let data = data_dir.display().to_string();
        let config = config_dir.display().to_string();
        let port_map = format!("{host_port}:{CONTAINER_PORT}");
        let user = host_user_spec()?;

        if verbose {
            eprintln!();
            eprintln!("── SearXNG / Docker ──");
            eprintln!("$ {}", format_run_command(host_port, data_dir, config_dir));
        }

        let mut child = Command::new("docker")
            .args([
                "run",
                "--rm",
                "--name",
                CONTAINER_NAME,
                "--user",
                &user,
                "-p",
                &port_map,
                "-v",
                &format!("{data}:/var/cache/searxng/"),
                "-v",
                &format!("{config}:/etc/searxng/"),
                "docker.io/searxng/searxng:latest",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| AgentError::Config(format!("failed to spawn searxng container: {e}")))?;

        let log_thread = child
            .stderr
            .take()
            .map(|stderr| spawn_log_forwarder(stderr, verbose));

        if verbose {
            eprintln!("SearXNG container started (pid {}, user {user})", child.id());
        }

        Ok(Self {
            child: Some(child),
            log_thread,
            host_port,
            verbose,
        })
    }
}

impl Drop for SearxngContainer {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            if self.verbose {
                eprintln!("Stopping SearXNG container…");
            }
            let _ = child.kill();
            let _ = child.wait();
        }
        // Killing the foreground `docker run` client does not always stop the
        // container (the daemon may keep it alive). Force-remove it by name so
        // the container is guaranteed to die with the app rather than orphan.
        let _ = docker_output(&["rm", "-f", CONTAINER_NAME]);
        if let Some(handle) = self.log_thread.take() {
            let _ = handle.join();
        }
    }
}

/// Map the container process to the current host user so bind mounts stay owned by you.
pub fn host_user_spec() -> Result<String> {
    let uid = id_output("-u")?;
    let gid = id_output("-g")?;
    Ok(format!("{uid}:{gid}"))
}

fn id_output(flag: &str) -> Result<String> {
    let output = Command::new("id")
        .arg(flag)
        .output()
        .map_err(|e| AgentError::Config(format!("failed to run id {flag}: {e}")))?;
    if !output.status.success() {
        return Err(AgentError::Config(format!(
            "id {flag} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

pub fn docker_available() -> bool {
    Command::new("docker")
        .args(["info"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

pub fn find_available_port(start: u16) -> Result<u16> {
    for port in start..start.saturating_add(1000) {
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return Ok(port);
        }
    }
    Err(AgentError::Config(format!(
        "no available TCP port found in range {start}..{}",
        start.saturating_add(1000)
    )))
}

pub fn format_run_command(host_port: u16, data_dir: &Path, config_dir: &Path) -> String {
    let data = shell_quote(&data_dir.display().to_string());
    let config = shell_quote(&config_dir.display().to_string());
    let user = host_user_spec().unwrap_or_else(|_| "?".into());
    format!(
        "docker run --rm --name {CONTAINER_NAME} --user {user} -p {host_port}:{CONTAINER_PORT} \
         -v {data}:/var/cache/searxng/ -v {config}:/etc/searxng/ \
         docker.io/searxng/searxng:latest"
    )
}

/// Force-remove any existing container using our reserved name before (re)starting.
/// A leftover container (from a previous crash or a stale run) would otherwise cause
/// a name collision, so we kill it first.
pub fn remove_stale_named_container(verbose: bool) {
    if verbose {
        eprintln!("Removing existing container `{CONTAINER_NAME}` if present…");
    }
    let _ = docker_output_logged(&["rm", "-f", CONTAINER_NAME], verbose);
}

fn shell_quote(value: &str) -> String {
    if value.contains(' ') || value.contains('\'') {
        format!("'{}'", value.replace('\'', "'\\''"))
    } else {
        value.to_string()
    }
}

fn format_docker_command(args: &[&str]) -> String {
    format!("docker {}", args.join(" "))
}

fn docker_output(args: &[&str]) -> Result<Output> {
    Command::new("docker")
        .args(args)
        .output()
        .map_err(|e| AgentError::Config(format!("failed to run docker: {e}")))
}

fn log_docker_command(args: &[&str]) {
    eprintln!();
    eprintln!("── SearXNG / Docker ──");
    eprintln!("$ {}", format_docker_command(args));
}

fn log_docker_result(output: &Output) {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stdout.trim().is_empty() {
        eprintln!("stdout:");
        for line in stdout.trim_end().lines() {
            eprintln!("  {line}");
        }
    }
    if !stderr.trim().is_empty() {
        eprintln!("stderr:");
        for line in stderr.trim_end().lines() {
            eprintln!("  {line}");
        }
    }
    eprintln!(
        "exit code: {}",
        output.status.code().unwrap_or(-1)
    );
}

fn docker_output_logged(args: &[&str], verbose: bool) -> Result<Output> {
    if verbose {
        log_docker_command(args);
    }
    let output = docker_output(args)?;
    if verbose {
        log_docker_result(&output);
    }
    Ok(output)
}

fn spawn_log_forwarder(stderr: impl std::io::Read + Send + 'static, verbose: bool) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let reader = BufReader::new(stderr);
        for line in reader.lines().flatten() {
            if verbose {
                eprintln!("  [searxng] {line}");
            }
        }
    })
}

pub async fn wait_for_health(base_url: &str, timeout: Duration, verbose: bool) -> bool {
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
    {
        Ok(client) => client,
        Err(_) => return false,
    };

    let health_url = format!("{}/healthz", base_url.trim_end_matches('/'));
    if verbose {
        eprintln!();
        eprintln!("── SearXNG / health check ──");
        eprintln!("Polling {health_url} (timeout {}s)…", timeout.as_secs());
    }

    let deadline = tokio::time::Instant::now() + timeout;
    let mut attempt = 0u32;

    while tokio::time::Instant::now() < deadline {
        attempt += 1;
        match client.get(&health_url).send().await {
            Ok(response) => {
                let status = response.status().as_u16();
                if verbose {
                    eprintln!("  attempt {attempt}: HTTP {status}");
                }
                if status == 200 {
                    if verbose {
                        eprintln!("SearXNG is ready at {base_url}");
                    }
                    return true;
                }
            }
            Err(e) => {
                if verbose {
                    eprintln!("  attempt {attempt}: {e}");
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }

    if verbose {
        eprintln!("SearXNG did not become healthy within {}s", timeout.as_secs());
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_available_port() {
        let port = find_available_port(DEFAULT_HOST_PORT_START).unwrap();
        assert!(port >= DEFAULT_HOST_PORT_START);
    }

    #[test]
    fn formats_run_command_with_quoted_paths() {
        let cmd = format_run_command(
            8888,
            Path::new("/home/user/.config/deep-research/searxng/data"),
            Path::new("/home/user/.config/deep-research/searxng/config"),
        );
        assert!(cmd.contains("docker run --rm"));
        assert!(cmd.contains("--user"));
        // Must stay in the foreground so the container dies with the app.
        assert!(!cmd.contains(" -d "));
        // Must use a stable name so stale containers can be force-removed first.
        assert!(cmd.contains("--name searxng-deep-research"));
        assert!(cmd.contains("-p 8888:8080"));
        assert!(cmd.contains("docker.io/searxng/searxng:latest"));
    }
}
