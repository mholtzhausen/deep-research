use crate::tools::{FetchUrlOutput, SearchHit, WebSearchOutput};
use rig::message::ToolCall;
use std::io::{self, Write};
use std::sync::mpsc::Sender;

const WEB_SEARCH_TOOL: &str = "web_search";
const FETCH_URL_TOOL: &str = "fetch_url";

#[derive(Debug, Clone)]
pub enum ProgressEvent {
    Thinking {
        reasoning: String,
        text: String,
    },
    SearchStarted {
        query: String,
        limit: u64,
    },
    SearchProvider {
        name: String,
        max_search_results: usize,
        max_searches: usize,
    },
    ModelLoadStarted {
        model: String,
    },
    ModelLoadFinished,
    SearchFinished {
        query: String,
        hits: Vec<SearchHit>,
        cached_until: Option<String>,
        error: Option<String>,
    },
    FetchStarted {
        url: String,
    },
    FetchFinished {
        url: String,
        chars: usize,
        format: String,
        cached_until: Option<String>,
        error: Option<String>,
    },
    ToolStarted {
        name: String,
    },
    Synthesizing,
    BudgetWarning {
        remaining: usize,
    },
    Complete {
        answer: String,
        suggested_filename: String,
    },
    Error {
        message: String,
    },
    /// An unrecoverable failure (e.g. a captured panic). The TUI must close so the message
    /// can be shown on the restored terminal rather than over the alternate screen.
    Fatal {
        message: String,
    },
}

#[derive(Debug, Clone)]
pub enum ProgressSink {
    Disabled,
    Stderr,
    Channel(Sender<ProgressEvent>),
}

#[derive(Debug, Clone)]
pub struct Progress {
    sink: ProgressSink,
}

impl Progress {
    pub fn new(enabled: bool) -> Self {
        Self {
            sink: if enabled {
                ProgressSink::Stderr
            } else {
                ProgressSink::Disabled
            },
        }
    }

    pub fn with_sink(sink: ProgressSink) -> Self {
        Self { sink }
    }

    fn send(&self, event: ProgressEvent) {
        match self.sink {
            ProgressSink::Disabled => {}
            ProgressSink::Stderr => self.emit_stderr(&event),
            ProgressSink::Channel(ref tx) => {
                let _ = tx.send(event);
            }
        }
    }

    pub fn section(&self, title: &str) {
        if matches!(self.sink, ProgressSink::Disabled) {
            return;
        }
        if matches!(self.sink, ProgressSink::Stderr) {
            let _ = writeln!(io::stderr());
            let _ = writeln!(io::stderr(), "── {title} ──");
        }
    }

    pub fn thinking(&self, reasoning: &str, text: &str) {
        if matches!(self.sink, ProgressSink::Disabled) {
            return;
        }

        let reasoning = reasoning.trim().to_string();
        let text = text.trim().to_string();
        if reasoning.is_empty() && text.is_empty() {
            return;
        }

        match self.sink {
            ProgressSink::Channel(_) => {
                self.send(ProgressEvent::Thinking { reasoning, text });
            }
            ProgressSink::Stderr => {
                self.section("Thinking");
                if !reasoning.is_empty() {
                    let _ = writeln!(io::stderr(), "{reasoning}");
                    if !text.is_empty() {
                        let _ = writeln!(io::stderr());
                    }
                }
                if !text.is_empty() {
                    let _ = writeln!(io::stderr(), "{text}");
                }
                let _ = writeln!(io::stderr());
            }
            ProgressSink::Disabled => {}
        }
    }

    pub fn tool_started(&self, call: &ToolCall) {
        if matches!(self.sink, ProgressSink::Disabled) {
            return;
        }

        match call.function.name.as_str() {
            WEB_SEARCH_TOOL => {
                let query = call
                    .function
                    .arguments
                    .get("query")
                    .and_then(|v| v.as_str())
                    .unwrap_or("<unknown>")
                    .to_string();
                let limit = call
                    .function
                    .arguments
                    .get("limit")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(5);
                match self.sink {
                    ProgressSink::Channel(_) => {
                        self.send(ProgressEvent::SearchStarted { query, limit });
                    }
                    ProgressSink::Stderr => {
                        self.section("Search");
                        let _ = writeln!(io::stderr(), "Query: {query}");
                        let _ = writeln!(io::stderr(), "Limit: {limit}");
                    }
                    ProgressSink::Disabled => {}
                }
            }
            FETCH_URL_TOOL => {
                let url = call
                    .function
                    .arguments
                    .get("url")
                    .and_then(|v| v.as_str())
                    .unwrap_or("<unknown>")
                    .to_string();
                match self.sink {
                    ProgressSink::Channel(_) => {
                        self.send(ProgressEvent::FetchStarted { url });
                    }
                    ProgressSink::Stderr => {
                        self.section("Reading");
                        let _ = writeln!(io::stderr(), "URL: {url}");
                        if url.to_ascii_lowercase().contains(".pdf") {
                            let _ = writeln!(io::stderr(), "Format: PDF");
                        }
                    }
                    ProgressSink::Disabled => {}
                }
            }
            other => {
                match self.sink {
                    ProgressSink::Channel(_) => {
                        self.send(ProgressEvent::ToolStarted {
                            name: other.to_string(),
                        });
                    }
                    ProgressSink::Stderr => {
                        self.section("Tool");
                        let _ = writeln!(io::stderr(), "Name: {other}");
                    }
                    ProgressSink::Disabled => {}
                }
            }
        }
    }

    pub fn tool_finished(&self, call: &ToolCall, output: &str) {
        if matches!(self.sink, ProgressSink::Disabled) {
            return;
        }

        let name = call.function.name.as_str();
        match name {
            WEB_SEARCH_TOOL => self.finish_search(call, output),
            FETCH_URL_TOOL => self.finish_fetch(call, output),
            _ => {
                if matches!(self.sink, ProgressSink::Stderr) {
                    let _ = writeln!(io::stderr(), "Done");
                    let _ = writeln!(io::stderr());
                }
            }
        }
    }

    fn finish_search(&self, call: &ToolCall, output: &str) {
        let query = call
            .function
            .arguments
            .get("query")
            .and_then(|v| v.as_str())
            .unwrap_or("<unknown>")
            .to_string();
        let (hits, cached_until, error) = parse_search_output(output);

        match self.sink {
            ProgressSink::Channel(_) => {
                self.send(ProgressEvent::SearchFinished {
                    query,
                    hits,
                    cached_until,
                    error,
                });
            }
            ProgressSink::Stderr => self.emit_search_stderr(output),
            ProgressSink::Disabled => {}
        }
    }

    fn finish_fetch(&self, call: &ToolCall, output: &str) {
        let url = call
            .function
            .arguments
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or("<unknown>")
            .to_string();
        let (chars, format, cached_until, error) = parse_fetch_output(output);

        match self.sink {
            ProgressSink::Channel(_) => {
                self.send(ProgressEvent::FetchFinished {
                    url,
                    chars,
                    format,
                    cached_until,
                    error,
                });
            }
            ProgressSink::Stderr => self.emit_fetch_stderr(output),
            ProgressSink::Disabled => {}
        }
    }

    pub fn synthesizing(&self) {
        if matches!(self.sink, ProgressSink::Disabled) {
            return;
        }
        match self.sink {
            ProgressSink::Channel(_) => self.send(ProgressEvent::Synthesizing),
            ProgressSink::Stderr => self.section("Synthesizing"),
            ProgressSink::Disabled => {}
        }
    }

    pub fn budget_warning(&self, remaining: usize) {
        if matches!(self.sink, ProgressSink::Disabled) {
            return;
        }
        match self.sink {
            ProgressSink::Channel(_) => {
                self.send(ProgressEvent::BudgetWarning { remaining });
            }
            ProgressSink::Stderr => {
                let _ = writeln!(
                    io::stderr(),
                    "(budget warning: {remaining} tool call(s) remaining)"
                );
                let _ = writeln!(io::stderr());
            }
            ProgressSink::Disabled => {}
        }
    }

    fn emit_stderr(&self, event: &ProgressEvent) {
        match event {
            ProgressEvent::Thinking { reasoning, text } => {
                self.thinking(reasoning, text);
            }
            ProgressEvent::SearchStarted { query, limit } => {
                self.section("Search");
                let _ = writeln!(io::stderr(), "Query: {query}");
                let _ = writeln!(io::stderr(), "Limit: {limit}");
            }
            ProgressEvent::SearchProvider { .. } => {}
            ProgressEvent::ModelLoadStarted { model } => {
                let _ = writeln!(
                    io::stderr(),
                    "Loading model {model} (this may take several minutes)..."
                );
            }
            ProgressEvent::ModelLoadFinished => {
                let _ = writeln!(io::stderr(), "Model loaded.");
            }
            ProgressEvent::SearchFinished { .. } => self.emit_search_stderr_from_event(event),
            ProgressEvent::FetchStarted { url } => {
                self.section("Reading");
                let _ = writeln!(io::stderr(), "URL: {url}");
            }
            ProgressEvent::FetchFinished { .. } => self.emit_fetch_stderr_from_event(event),
            ProgressEvent::ToolStarted { name } => {
                self.section("Tool");
                let _ = writeln!(io::stderr(), "Name: {name}");
            }
            ProgressEvent::Synthesizing => self.section("Synthesizing"),
            ProgressEvent::BudgetWarning { remaining } => {
                let _ = writeln!(
                    io::stderr(),
                    "(budget warning: {remaining} tool call(s) remaining)"
                );
                let _ = writeln!(io::stderr());
            }
            ProgressEvent::Complete { answer, .. } => {
                let _ = writeln!(io::stderr());
                let _ = writeln!(io::stderr(), "── Answer ──");
                let _ = writeln!(io::stdout(), "{answer}");
            }
            ProgressEvent::Error { message } => {
                let _ = writeln!(io::stderr(), "Error: {message}");
            }
            ProgressEvent::Fatal { message } => {
                let _ = writeln!(io::stderr(), "Fatal: {message}");
            }
        }
    }

    fn emit_search_stderr(&self, output: &str) {
        if let Ok(output) = serde_json::from_str::<WebSearchOutput>(output) {
            if let Some(until) = &output.cached_until {
                let _ = writeln!(io::stderr(), "[cached until {until}]");
            }
            let hits = output.results;
            let _ = writeln!(io::stderr(), "Results: {} hit(s)", hits.len());
            for hit in hits {
                emit_hit_stderr(&hit);
            }
        } else if let Ok(hits) = serde_json::from_str::<Vec<SearchHit>>(output) {
            let _ = writeln!(io::stderr(), "Results: {} hit(s)", hits.len());
            for hit in hits {
                emit_hit_stderr(&hit);
            }
        } else if output.starts_with("tool error:") {
            let _ = writeln!(
                io::stderr(),
                "Failed: {}",
                output.trim_start_matches("tool error: ").trim()
            );
        } else {
            let _ = writeln!(io::stderr(), "Done");
        }
        let _ = writeln!(io::stderr());
    }

    fn emit_fetch_stderr(&self, output: &str) {
        if output.starts_with("tool error:") {
            let _ = writeln!(
                io::stderr(),
                "Failed: {}",
                output.trim_start_matches("tool error: ").trim()
            );
        } else {
            let (chars, format, cached_until) =
                serde_json::from_str::<FetchUrlOutput>(output)
                    .map(|parsed| {
                        let format = if parsed.content.contains("Format: PDF\n") {
                            "PDF"
                        } else {
                            "HTML"
                        };
                        (
                            parsed.content.chars().count(),
                            format,
                            parsed.cached_until,
                        )
                    })
                    .unwrap_or_else(|_| (output.chars().count(), "unknown", None));
            if let Some(until) = cached_until {
                let _ = writeln!(io::stderr(), "[cached until {until}]");
            }
            let _ = writeln!(io::stderr(), "Read: {chars} character(s) ({format})");
        }
        let _ = writeln!(io::stderr());
    }

    fn emit_search_stderr_from_event(&self, event: &ProgressEvent) {
        if let ProgressEvent::SearchFinished {
            hits,
            cached_until,
            error,
            ..
        } = event
        {
            if let Some(until) = cached_until {
                let _ = writeln!(io::stderr(), "[cached until {until}]");
            }
            if let Some(err) = error {
                let _ = writeln!(io::stderr(), "Failed: {err}");
            } else {
                let _ = writeln!(io::stderr(), "Results: {} hit(s)", hits.len());
                for hit in hits {
                    emit_hit_stderr(hit);
                }
            }
            let _ = writeln!(io::stderr());
        }
    }

    fn emit_fetch_stderr_from_event(&self, event: &ProgressEvent) {
        if let ProgressEvent::FetchFinished {
            chars,
            format,
            cached_until,
            error,
            ..
        } = event
        {
            if let Some(err) = error {
                let _ = writeln!(io::stderr(), "Failed: {err}");
            } else {
                if let Some(until) = cached_until {
                    let _ = writeln!(io::stderr(), "[cached until {until}]");
                }
                let _ = writeln!(io::stderr(), "Read: {chars} character(s) ({format})");
            }
            let _ = writeln!(io::stderr());
        }
    }
}

fn emit_hit_stderr(hit: &SearchHit) {
    let title = if hit.title.is_empty() {
        hit.url.as_str()
    } else {
        hit.title.as_str()
    };
    let _ = writeln!(io::stderr(), "  - {title}");
    if !hit.title.is_empty() && !hit.url.is_empty() {
        let _ = writeln!(io::stderr(), "    {}", hit.url);
    }
}

fn parse_search_output(output: &str) -> (Vec<SearchHit>, Option<String>, Option<String>) {
    if output.starts_with("tool error:") {
        return (
            Vec::new(),
            None,
            Some(output.trim_start_matches("tool error: ").trim().to_string()),
        );
    }

    if let Ok(parsed) = serde_json::from_str::<WebSearchOutput>(output) {
        return (parsed.results, parsed.cached_until, None);
    }

    if let Ok(hits) = serde_json::from_str::<Vec<SearchHit>>(output) {
        return (hits, None, None);
    }

    (Vec::new(), None, None)
}

fn parse_fetch_output(output: &str) -> (usize, String, Option<String>, Option<String>) {
    if output.starts_with("tool error:") {
        return (
            0,
            String::new(),
            None,
            Some(output.trim_start_matches("tool error: ").trim().to_string()),
        );
    }

    serde_json::from_str::<FetchUrlOutput>(output)
        .map(|parsed| {
            let format = if parsed.content.contains("Format: PDF\n") {
                "PDF".to_string()
            } else {
                "HTML".to_string()
            };
            (
                parsed.content.chars().count(),
                format,
                parsed.cached_until,
                None,
            )
        })
        .unwrap_or_else(|_| (output.chars().count(), "unknown".to_string(), None, None))
}
