use crate::config::SearchConfig;
use crate::error::{AgentError, Result};
use crate::searxng::{normalize_host, start_standalone_session};
use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use std::path::Path;
use std::time::Duration;

/// Start SearXNG, print the web UI URL, and wait until Esc or Ctrl+C.
/// When `search.searxng.host` is set, prints the host URL and exits immediately.
pub async fn run_standalone(
    config_dir: &Path,
    search: &SearchConfig,
    verbose: bool,
) -> Result<()> {
    if let Some(host) = &search.searxng.host {
        println!("{}", normalize_host(host));
        return Ok(());
    }

    let session = start_standalone_session(config_dir, &search.searxng, verbose).await?;
    let url = session.endpoint.base_url.clone();

    println!();
    println!("SearXNG is running.");
    println!("  Web UI:  {url}");
    println!("  Search:  {url}/search?format={}", search.searxng.format.as_str());
    println!();
    println!("Press Esc or Ctrl+C to stop.");

    wait_for_shutdown().await?;
    // `session` drops here, stopping the container and removing ~/.config/deep-research/searxng.
    Ok(())
}

async fn wait_for_shutdown() -> Result<()> {
    tokio::select! {
        res = tokio::signal::ctrl_c() => {
            res.map_err(|e| AgentError::Output(format!("failed to listen for Ctrl+C: {e}")))?;
            println!();
            Ok(())
        }
        res = tokio::task::spawn_blocking(wait_for_escape) => {
            res.map_err(|e| AgentError::Output(format!("keyboard listener failed: {e}")))?
        }
    }
}

fn wait_for_escape() -> Result<()> {
    crossterm::terminal::enable_raw_mode().map_err(|e| {
        AgentError::Output(format!("failed to enable raw mode for Esc listener: {e}"))
    })?;

    let result = (|| -> Result<()> {
        loop {
            if event::poll(Duration::from_millis(100)).map_err(|e| {
                AgentError::Output(format!("failed to poll keyboard: {e}"))
            })? {
                match event::read() {
                    Ok(Event::Key(key)) => {
                        if key.kind == KeyEventKind::Press
                            && key.code == KeyCode::Esc
                            && key.modifiers.is_empty()
                        {
                            println!();
                            return Ok(());
                        }
                    }
                    Ok(_) => {}
                    Err(e) => {
                        return Err(AgentError::Output(format!(
                            "failed to read keyboard: {e}"
                        )));
                    }
                }
            }
        }
    })();

    let _ = crossterm::terminal::disable_raw_mode();
    result
}
