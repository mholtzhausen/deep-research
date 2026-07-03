use crate::tools::{FetchUrlOutput, SearchHit, WebSearchOutput};
use rig::message::ToolCall;
use std::io::{self, Write};

const WEB_SEARCH_TOOL: &str = "web_search";
const FETCH_URL_TOOL: &str = "fetch_url";

#[derive(Debug, Clone, Copy)]
pub struct Progress {
    enabled: bool,
}

impl Progress {
    pub fn new(enabled: bool) -> Self {
        Self { enabled }
    }

    pub fn section(&self, title: &str) {
        if !self.enabled {
            return;
        }
        let _ = writeln!(io::stderr());
        let _ = writeln!(io::stderr(), "── {title} ──");
    }

    pub fn thinking(&self, reasoning: &str, text: &str) {
        if !self.enabled {
            return;
        }

        let reasoning = reasoning.trim();
        let text = text.trim();
        if reasoning.is_empty() && text.is_empty() {
            return;
        }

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

    pub fn tool_started(&self, call: &ToolCall) {
        if !self.enabled {
            return;
        }

        match call.function.name.as_str() {
            WEB_SEARCH_TOOL => {
                let query = call
                    .function
                    .arguments
                    .get("query")
                    .and_then(|v| v.as_str())
                    .unwrap_or("<unknown>");
                let limit = call
                    .function
                    .arguments
                    .get("limit")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(5);
                self.section("Search");
                let _ = writeln!(io::stderr(), "Query: {query}");
                let _ = writeln!(io::stderr(), "Limit: {limit}");
            }
            FETCH_URL_TOOL => {
                let url = call
                    .function
                    .arguments
                    .get("url")
                    .and_then(|v| v.as_str())
                    .unwrap_or("<unknown>");
                self.section("Reading");
                let _ = writeln!(io::stderr(), "URL: {url}");
                if url.to_ascii_lowercase().contains(".pdf") {
                    let _ = writeln!(io::stderr(), "Format: PDF");
                }
            }
            other => {
                self.section("Tool");
                let _ = writeln!(io::stderr(), "Name: {other}");
            }
        }
    }

    pub fn tool_finished(&self, name: &str, output: &str) {
        if !self.enabled {
            return;
        }

        match name {
            WEB_SEARCH_TOOL => {
                if let Ok(output) = serde_json::from_str::<WebSearchOutput>(output) {
                    if let Some(until) = &output.cached_until {
                        let _ = writeln!(io::stderr(), "[cached until {until}]");
                    }
                    let hits = output.results;
                    let _ = writeln!(io::stderr(), "Results: {} hit(s)", hits.len());
                    for hit in hits {
                        let title = if hit.title.is_empty() {
                            hit.url.as_str()
                        } else {
                            hit.title.as_str()
                        };
                        let _ = writeln!(io::stderr(), "  - {title}");
                        if !hit.title.is_empty() && !hit.url.is_empty() {
                            let _ = writeln!(io::stderr(), "    {url}", url = hit.url);
                        }
                    }
                } else if let Ok(hits) = serde_json::from_str::<Vec<SearchHit>>(output) {
                    let _ = writeln!(io::stderr(), "Results: {} hit(s)", hits.len());
                    for hit in hits {
                        let title = if hit.title.is_empty() {
                            hit.url.as_str()
                        } else {
                            hit.title.as_str()
                        };
                        let _ = writeln!(io::stderr(), "  - {title}");
                        if !hit.title.is_empty() && !hit.url.is_empty() {
                            let _ = writeln!(io::stderr(), "    {url}", url = hit.url);
                        }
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
            FETCH_URL_TOOL => {
                if output.starts_with("tool error:") {
                    let _ = writeln!(io::stderr(), "Failed: {}", output.trim_start_matches("tool error: ").trim());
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
            _ => {
                let _ = writeln!(io::stderr(), "Done");
                let _ = writeln!(io::stderr());
            }
        }
    }

    pub fn synthesizing(&self) {
        if !self.enabled {
            return;
        }
        self.section("Synthesizing");
    }

    pub fn budget_warning(&self, remaining: usize) {
        if !self.enabled {
            return;
        }
        let _ = writeln!(
            io::stderr(),
            "(budget warning: {remaining} tool call(s) remaining)"
        );
        let _ = writeln!(io::stderr());
    }
}
