use clap::{Args, Parser, Subcommand, ValueEnum};
use deep_research::{
    build_agent, lms, reset_prompts, Config, OpenAiProvider, ProgressEvent, ProgressSink,
    SearchProviderId,
};
use futures::FutureExt;
use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing_subscriber::EnvFilter;

/// Grace period granted to in-flight blocking work (e.g. tokio-managed
/// `getaddrinfo` DNS lookups) when tearing the runtime down. Any blocking
/// threads still running after this are detached rather than joined, so a
/// stuck resolver can never hold the process open. The OS reaps the leaked
/// threads when the process exits immediately afterwards.
const RUNTIME_SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, ValueEnum)]
enum SearchProviderArg {
    Brave,
    Serp,
    Serper,
}

impl From<SearchProviderArg> for SearchProviderId {
    fn from(value: SearchProviderArg) -> Self {
        match value {
            SearchProviderArg::Brave => Self::Brave,
            SearchProviderArg::Serp => Self::Serp,
            SearchProviderArg::Serper => Self::Serper,
        }
    }
}

#[derive(Debug, Parser)]
#[command(
    name = "deep-research",
    about = "Deep research agent with tool-call budgeting",
    args_conflicts_with_subcommands = true
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,

    /// Research question (shorthand for the `query` command)
    question: Option<String>,

    #[command(flatten)]
    query_flags: QueryFlags,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run a deep-research query (default)
    Query {
        /// Research question to investigate
        question: String,

        #[command(flatten)]
        flags: QueryFlags,
    },
    /// Start a local SearXNG instance and wait until Esc or Ctrl+C
    Search {
        #[command(flatten)]
        flags: SearchFlags,
    },
    /// Reset prompt templates in the config directory to bundled defaults
    ResetPrompts {
        /// Path to config file (default: ~/.config/deep-research/config.yml)
        #[arg(long)]
        config: Option<PathBuf>,
    },
}

#[derive(Debug, Args, Default, Clone)]
struct QueryFlags {
    /// Path to config file (default: ~/.config/deep-research/config.yml)
    #[arg(long)]
    config: Option<PathBuf>,

    /// Override openai.model from config
    #[arg(long)]
    model: Option<String>,

    /// Override agent.max_tool_calls from config
    #[arg(long)]
    max_tool_calls: Option<usize>,

    /// Override search.provider from config
    #[arg(long, value_enum)]
    search_provider: Option<SearchProviderArg>,

    /// Suppress TUI and progress output; print answer to stdout
    #[arg(long)]
    quiet: bool,

    /// Write the answer to this file (markdown). If the file exists, a timestamp is appended to the name.
    #[arg(long)]
    output_file: Option<PathBuf>,

    /// Show SearXNG/Docker setup output on stderr
    #[arg(long)]
    verbose: bool,
}

#[derive(Debug, Args, Default, Clone)]
struct SearchFlags {
    /// Path to config file (default: ~/.config/deep-research/config.yml)
    #[arg(long)]
    config: Option<PathBuf>,

    /// Show SearXNG/Docker setup output on stderr
    #[arg(long)]
    verbose: bool,
}

fn init_tracing(quiet: bool) {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("off"));
    if quiet {
        tracing_subscriber::fmt().with_env_filter(filter).init();
    } else {
        tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_writer(std::io::sink)
            .init();
    }
}

fn load_config(path: Option<&PathBuf>) -> deep_research::Result<Config> {
    match path {
        Some(path) => Config::load_from(path),
        None => Config::load(),
    }
}

fn main() -> deep_research::Result<()> {
    // Build the runtime explicitly (rather than via `#[tokio::main]`) so we control
    // teardown. The implicit drop of a multi-threaded runtime blocks until every
    // blocking-pool thread finishes; reqwest performs DNS resolution (`getaddrinfo`)
    // on that pool, and a request-level timeout cancels the *future* but not the
    // underlying OS thread. A slow/unresponsive resolver could therefore stall exit
    // for the full system resolver timeout (~60s). `shutdown_timeout` bounds that wait.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| {
            deep_research::AgentError::Output(format!("failed to build async runtime: {e}"))
        })?;

    let result = runtime.block_on(async_main());

    // All essential cleanup (SearXNG container teardown, terminal restore, output)
    // has already run inside `block_on`. Cap how long we wait on any lingering
    // blocking threads so a stuck DNS lookup can't freeze the exit.
    runtime.shutdown_timeout(RUNTIME_SHUTDOWN_GRACE);

    result
}

async fn async_main() -> deep_research::Result<()> {
    let cli = Cli::parse();

    match cli.command {
        None => {
            let question = cli.question.ok_or_else(|| {
                deep_research::AgentError::Config(
                    "missing research question; pass a question or use `deep-research query`"
                        .into(),
                )
            })?;
            run_query(question, cli.query_flags).await
        }
        Some(Command::Query { question, flags }) => run_query(question, flags).await,
        Some(Command::Search { flags }) => run_search(flags).await,
        Some(Command::ResetPrompts { config }) => run_reset_prompts(config).await,
    }
}

async fn run_query(question: String, flags: QueryFlags) -> deep_research::Result<()> {
    init_tracing(flags.quiet);

    let config = load_config(flags.config.as_ref())?.with_overrides(
        flags.model.clone(),
        flags.max_tool_calls,
        flags
            .search_provider
            .as_ref()
            .map(|p| SearchProviderId::from(p.clone())),
    )?;

    if flags.quiet {
        return run_quiet(&config, &question, &flags).await;
    }

    run_tui(&config, &question, &flags).await
}

async fn run_search(flags: SearchFlags) -> deep_research::Result<()> {
    init_tracing(true);

    let config = load_config(flags.config.as_ref())?;
    deep_research::searxng::run_standalone(
        &config.config_dir(),
        &config.search,
        flags.verbose,
    )
    .await
}

async fn run_reset_prompts(config_path: Option<PathBuf>) -> deep_research::Result<()> {
    let config = load_config(config_path.as_ref())?;
    reset_prompts(&config.config_dir())?;
    eprintln!(
        "Reset prompt templates in {}",
        config.config_dir().join("prompts").display()
    );
    Ok(())
}

async fn run_quiet(
    config: &Config,
    question: &str,
    flags: &QueryFlags,
) -> deep_research::Result<()> {
    if config.openai_provider == OpenAiProvider::Lms {
        eprintln!(
            "Loading model {} (this may take several minutes)...",
            config.openai_model
        );
        lms::load_model(config).await?;
        eprintln!("Model loaded.");
    }

    let (mut agent, _, _searxng) = build_agent(config, flags.verbose).await?;
    agent.set_verbose(false);
    let answer = agent.run(question).await?;

    if let Some(path) = &flags.output_file {
        let written = deep_research::output::write_markdown_output(path, question, &answer)?;
        eprintln!("Wrote answer to {}", written.display());
    }

    println!("{answer}");
    Ok(())
}

async fn run_tui(
    config: &Config,
    question: &str,
    flags: &QueryFlags,
) -> deep_research::Result<()> {
    let (tx, rx) = mpsc::channel();
    let question_owned = question.to_string();

    let first_provider = config
        .search
        .providers
        .first()
        .map(|id| id.as_str())
        .unwrap_or("searxng");
    let (max_search_results, max_searches) = config.search.limits_for_label(first_provider);
    let limits = deep_research::tui::ResearchLimits {
        max_search_results,
        max_searches,
        max_url_reads: config.max_url_reads,
    };

    let persistence = deep_research::tui::PersistenceSettings {
        auto_save: config.persistence.enabled,
        default_dir: config.persistence.path.clone(),
    };

    let tui_handle = std::thread::spawn(move || {
        deep_research::tui::run(rx, question_owned, limits, persistence)
    });

    if config.openai_provider == OpenAiProvider::Lms {
        let _ = tx.send(ProgressEvent::ModelLoadStarted {
            model: config.openai_model.clone(),
        });
        if let Err(e) = lms::load_model(config).await {
            let message = e.to_string();
            let _ = tx.send(ProgressEvent::Error {
                message: message.clone(),
            });
            let _ = tx.send(ProgressEvent::Fatal { message });
            let tui_outcome = tui_handle
                .join()
                .map_err(|_| deep_research::AgentError::Output("TUI thread panicked".into()))?
                .map_err(|e| deep_research::AgentError::Output(format!("TUI error: {e}")))?;
            let _ = tui_outcome;
            return Err(e);
        }
        let _ = tx.send(ProgressEvent::ModelLoadFinished);
    }

    let (mut agent, search_provider, _searxng) = build_agent(config, flags.verbose).await?;
    let (max_search_results, max_searches) = config.search.limits_for_label(search_provider);
    let _ = tx.send(ProgressEvent::SearchProvider {
        name: deep_research::search_provider_display_name(search_provider).to_string(),
        max_search_results,
        max_searches,
    });
    agent.set_progress_sink(ProgressSink::Channel(tx.clone()));

    // Install a panic hook that captures the message instead of writing it to stderr, which
    // would otherwise corrupt the TUI's alternate screen. We restore the previous hook as
    // soon as the run completes.
    let panic_slot: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let hook_slot = Arc::clone(&panic_slot);
    let previous_hook = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        if let Ok(mut slot) = hook_slot.lock() {
            *slot = Some(info.to_string());
        }
    }));

    // `catch_unwind` turns a panic in the agent (or any tool it awaits) into a value we can
    // handle, so the TUI thread's RAII guard still runs and restores the terminal.
    let run_result = AssertUnwindSafe(agent.run(question)).catch_unwind().await;

    panic::set_hook(previous_hook);

    let captured_panic = panic_slot.lock().ok().and_then(|slot| slot.clone());

    match &run_result {
        Ok(Ok(answer)) => {
            let slug =
                deep_research::output::generate_filename_slug(config, question, answer).await;
            let suggested_filename = deep_research::output::default_save_filename(&slug);
            let _ = tx.send(ProgressEvent::Complete {
                answer: answer.clone(),
                suggested_filename,
            });
        }
        Ok(Err(e)) => {
            let _ = tx.send(ProgressEvent::Error {
                message: e.to_string(),
            });
        }
        Err(_) => {
            let message = captured_panic
                .clone()
                .unwrap_or_else(|| "internal panic".to_string());
            let _ = tx.send(ProgressEvent::Fatal { message });
        }
    }

    let tui_outcome = tui_handle
        .join()
        .map_err(|_| deep_research::AgentError::Output("TUI thread panicked".into()))?
        .map_err(|e| deep_research::AgentError::Output(format!("TUI error: {e}")))?;

    // The TUI has now closed and the terminal is restored, so it is safe to print.
    match run_result {
        Ok(Ok(answer)) => {
            if let Some(path) = &flags.output_file {
                let written =
                    deep_research::output::write_markdown_output(path, question, &answer)?;
                eprintln!("Wrote answer to {}", written.display());
            }

            if let Some(path) = tui_outcome.saved_path {
                eprintln!("Saved answer to {}", path.display());
            }

            Ok(())
        }
        Ok(Err(e)) => Err(e),
        Err(_) => {
            let message = captured_panic.unwrap_or_else(|| "internal panic".to_string());
            eprintln!("\ndeep-research stopped due to a fatal error:\n{message}");
            Err(deep_research::AgentError::Output(format!(
                "fatal error: {message}"
            )))
        }
    }
}
