use clap::{Args, Parser, Subcommand, ValueEnum};
use deep_research::{build_agent, Config, ProgressEvent, ProgressSink, SearchProviderKind};
use std::path::PathBuf;
use std::sync::mpsc;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Clone, ValueEnum)]
enum SearchProviderArg {
    Brave,
    Serp,
    Serper,
}

impl From<SearchProviderArg> for SearchProviderKind {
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

#[tokio::main]
async fn main() -> deep_research::Result<()> {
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
            .map(|p| SearchProviderKind::from(p.clone())),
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
        &config.searxng,
        flags.verbose,
    )
    .await
}

async fn run_quiet(
    config: &Config,
    question: &str,
    flags: &QueryFlags,
) -> deep_research::Result<()> {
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
    let (mut agent, search_provider, _searxng) = build_agent(config, flags.verbose).await?;

    let (tx, rx) = mpsc::channel();
    let question_owned = question.to_string();

    let tui_handle = std::thread::spawn(move || deep_research::tui::run(rx, question_owned));
    let _ = tx.send(ProgressEvent::SearchProvider {
        name: deep_research::search_provider_display_name(search_provider).to_string(),
    });
    agent.set_progress_sink(ProgressSink::Channel(tx.clone()));

    let result = agent.run(question).await;

    match &result {
        Ok(answer) => {
            let _ = tx.send(ProgressEvent::Complete {
                answer: answer.clone(),
            });
        }
        Err(e) => {
            let _ = tx.send(ProgressEvent::Error {
                message: e.to_string(),
            });
        }
    }

    let tui_outcome = tui_handle
        .join()
        .map_err(|_| deep_research::AgentError::Output("TUI thread panicked".into()))?
        .map_err(|e| deep_research::AgentError::Output(format!("TUI error: {e}")))?;

    let answer = result?;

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
