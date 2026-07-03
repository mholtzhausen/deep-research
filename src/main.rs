use clap::{Parser, ValueEnum};
use deep_research::{build_agent, Config, ProgressEvent, ProgressSink, SearchProviderKind};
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
#[command(name = "deep-research", about = "Deep research agent with tool-call budgeting")]
struct Args {
    /// Research question to investigate
    question: String,

    /// Path to config file (default: ~/.config/deep-research/config.yml)
    #[arg(long)]
    config: Option<std::path::PathBuf>,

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
    output_file: Option<std::path::PathBuf>,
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

#[tokio::main]
async fn main() -> deep_research::Result<()> {
    let args = Args::parse();
    init_tracing(args.quiet);

    let config = match args.config.as_deref() {
        Some(path) => Config::load_from(path)?,
        None => Config::load()?,
    }
    .with_overrides(
        args.model.clone(),
        args.max_tool_calls,
        args.search_provider.as_ref().map(|p| SearchProviderKind::from(p.clone())),
    )?;

    if args.quiet {
        return run_quiet(&config, &args).await;
    }

    run_tui(&config, &args).await
}

async fn run_quiet(config: &Config, args: &Args) -> deep_research::Result<()> {
    let mut agent = build_agent(config)?;
    agent.set_verbose(false);
    let answer = agent.run(&args.question).await?;

    if let Some(path) = &args.output_file {
        let written =
            deep_research::output::write_markdown_output(path, &args.question, &answer)?;
        eprintln!("Wrote answer to {}", written.display());
    }

    println!("{answer}");
    Ok(())
}

async fn run_tui(config: &Config, args: &Args) -> deep_research::Result<()> {
    let (tx, rx) = mpsc::channel();
    let question = args.question.clone();

    let tui_handle = std::thread::spawn(move || deep_research::tui::run(rx, question));

    let mut agent = build_agent(config)?;
    agent.set_progress_sink(ProgressSink::Channel(tx.clone()));

    let result = agent.run(&args.question).await;

    match result {
        Ok(answer) => {
            let _ = tx.send(ProgressEvent::Complete {
                answer: answer.clone(),
            });

            if let Some(path) = &args.output_file {
                let _ = deep_research::output::write_markdown_output(
                    path,
                    &args.question,
                    &answer,
                )?;
            }
        }
        Err(e) => {
            let message = e.to_string();
            let _ = tx.send(ProgressEvent::Error {
                message: message.clone(),
            });
            let _ = tui_handle.join();
            return Err(e);
        }
    }

    let tui_outcome = tui_handle
        .join()
        .map_err(|_| deep_research::AgentError::Output("TUI thread panicked".into()))?
        .map_err(|e| deep_research::AgentError::Output(format!("TUI error: {e}")))?;

    if let Some(path) = tui_outcome.saved_path {
        eprintln!("Saved answer to {}", path.display());
    }

    Ok(())
}
