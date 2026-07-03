use clap::{Parser, ValueEnum};
use deep_research::{build_agent, Config, SearchProviderKind};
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

  /// Suppress progress output (searches, reads, thinking)
  #[arg(long)]
  quiet: bool,

  /// Write the answer to this file (markdown). If the file exists, a timestamp is appended to the name.
  #[arg(long)]
  output_file: Option<std::path::PathBuf>,
}

#[tokio::main]
async fn main() -> deep_research::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .init();

    let args = Args::parse();
    let config = match args.config.as_deref() {
        Some(path) => Config::load_from(path)?,
        None => Config::load()?,
    }
    .with_overrides(
        args.model,
        args.max_tool_calls,
        args.search_provider.map(Into::into),
    )?;

    let mut agent = build_agent(&config)?;
    agent.set_verbose(!args.quiet);
    let answer = agent.run(&args.question).await?;

    if let Some(path) = &args.output_file {
        let written =
            deep_research::output::write_markdown_output(path, &args.question, &answer)?;
        if !args.quiet {
            eprintln!("Wrote answer to {}", written.display());
        }
    }

    if args.quiet {
        println!("{answer}");
    } else {
        eprintln!();
        eprintln!("── Answer ──");
        println!("{answer}");
    }
    Ok(())
}
