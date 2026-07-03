use crate::agent::budget::{calls_to_execute, remaining, should_soft_warn};
use crate::agent::progress::{Progress, ProgressSink};
use crate::error::{AgentError, Result};
use futures::stream::{FuturesUnordered, StreamExt};
use rig::completion::{
    CompletionModel, CompletionResponse, Message,
};
use rig::message::{AssistantContent, ToolCall, ToolChoice};
use rig::tool::{ToolSet, ToolSetError};
use std::sync::Arc;

const DEFAULT_PREAMBLE: &str = "\
You are a deep research assistant. Use web_search to discover relevant sources and \
fetch_url to read page content in depth. Synthesize findings into a clear, well-structured \
answer with source URLs cited inline.";

enum LoopState {
    Thinking,
    ExecutingTools(Vec<ToolCall>),
    Synthesizing,
    Done(String),
}

const WEB_SEARCH_TOOL: &str = "web_search";
const FETCH_URL_TOOL: &str = "fetch_url";

pub struct ResearchAgent<M> {
    model: M,
    toolset: Arc<ToolSet>,
    max_tool_calls: usize,
    tool_calls_used: usize,
    max_searches: usize,
    searches_used: usize,
    max_url_reads: usize,
    url_reads_used: usize,
    history: Vec<Message>,
    preamble: String,
    soft_warn_sent: bool,
    progress: Progress,
}

impl<M> ResearchAgent<M>
where
    M: CompletionModel,
{
    pub fn new(model: M, toolset: ToolSet, max_tool_calls: usize) -> Self {
        Self::with_verbose(model, toolset, max_tool_calls, true)
    }

    pub fn with_verbose(model: M, toolset: ToolSet, max_tool_calls: usize, verbose: bool) -> Self {
        Self {
            model,
            toolset: Arc::new(toolset),
            max_tool_calls,
            tool_calls_used: 0,
            max_searches: usize::MAX,
            searches_used: 0,
            max_url_reads: usize::MAX,
            url_reads_used: 0,
            history: Vec::new(),
            preamble: DEFAULT_PREAMBLE.to_string(),
            soft_warn_sent: false,
            progress: Progress::new(verbose),
        }
    }

    /// Caps how many `web_search` and `fetch_url` calls the agent may dispatch over the
    /// whole run, independently of the shared `max_tool_calls` budget. Values of `0` are
    /// treated as "unlimited" so callers can opt out per tool type.
    pub fn set_tool_limits(&mut self, max_searches: usize, max_url_reads: usize) {
        self.max_searches = if max_searches == 0 {
            usize::MAX
        } else {
            max_searches
        };
        self.max_url_reads = if max_url_reads == 0 {
            usize::MAX
        } else {
            max_url_reads
        };
    }

    pub fn set_verbose(&mut self, verbose: bool) {
        self.progress = Progress::new(verbose);
    }

    pub fn set_progress_sink(&mut self, sink: ProgressSink) {
        self.progress = Progress::with_sink(sink);
    }

    pub async fn run(&mut self, question: &str) -> Result<String> {
        self.history.push(Message::user(question));
        let mut state = LoopState::Thinking;

        loop {
            state = match state {
                LoopState::Thinking => self.thinking().await?,
                LoopState::ExecutingTools(calls) => self.executing_tools(calls).await?,
                LoopState::Synthesizing => self.synthesizing().await?,
                LoopState::Done(answer) => return Ok(answer),
            };
        }
    }

    async fn thinking(&mut self) -> Result<LoopState> {
        let budget_remaining = remaining(self.tool_calls_used, self.max_tool_calls);
        if budget_remaining == 0 {
            return Ok(LoopState::Synthesizing);
        }

        if should_soft_warn(budget_remaining, self.max_tool_calls) && !self.soft_warn_sent {
            self.history.push(Message::system(format!(
                "{budget_remaining} tool calls remaining — begin wrapping up research soon."
            )));
            self.progress.budget_warning(budget_remaining);
            self.soft_warn_sent = true;
        }

        let response = self.call_model(true).await?;
        let parsed = parse_response(response);
        self.history.push(parsed.assistant);

        self.progress.thinking(&parsed.reasoning, &parsed.text);

        if parsed.tool_calls.is_empty() {
            Ok(LoopState::Done(parsed.text))
        } else {
            Ok(LoopState::ExecutingTools(parsed.tool_calls))
        }
    }

    async fn executing_tools(&mut self, calls: Vec<ToolCall>) -> Result<LoopState> {
        let budget_remaining = remaining(self.tool_calls_used, self.max_tool_calls);
        let execute_count = calls_to_execute(calls.len(), budget_remaining);

        if execute_count == 0 {
            return Ok(LoopState::Synthesizing);
        }

        let selected = &calls[..execute_count];
        let dropped = calls.len() - execute_count;

        // Partition the tool-budget-approved calls into ones we actually dispatch and ones
        // rejected because a per-tool-type limit (searches / url reads) is exhausted. Each
        // rejected call still gets a tool_result so the model can adapt instead of looping.
        let mut to_run: Vec<ToolCall> = Vec::new();
        let mut limit_messages: Vec<Message> = Vec::new();

        for call in selected {
            match call.function.name.as_str() {
                WEB_SEARCH_TOOL if self.searches_used >= self.max_searches => {
                    limit_messages.push(limit_reached_message(
                        call,
                        &format!(
                            "search limit reached ({} search(es) used); do not issue more \
                             web_search calls — synthesize from the findings gathered so far.",
                            self.max_searches
                        ),
                    ));
                }
                FETCH_URL_TOOL if self.url_reads_used >= self.max_url_reads => {
                    limit_messages.push(limit_reached_message(
                        call,
                        &format!(
                            "URL read limit reached ({} read(s) used); do not fetch more URLs — \
                             synthesize from the content gathered so far.",
                            self.max_url_reads
                        ),
                    ));
                }
                WEB_SEARCH_TOOL => {
                    self.searches_used += 1;
                    to_run.push(call.clone());
                }
                FETCH_URL_TOOL => {
                    self.url_reads_used += 1;
                    to_run.push(call.clone());
                }
                _ => to_run.push(call.clone()),
            }
        }

        // Only dispatched calls consume the shared tool-call budget; rejected calls do no
        // work and must not burn budget (the empty-run guard below prevents infinite loops).
        self.tool_calls_used += to_run.len();

        let mut result_messages = self.execute_concurrent(&to_run).await?;
        result_messages.extend(limit_messages);
        self.history.extend(result_messages);

        if dropped > 0 {
            self.history.push(Message::system(format!(
                "Tool budget limit reached: {dropped} pending tool call(s) were not executed."
            )));
            return Ok(LoopState::Synthesizing);
        }

        // Every requested call was blocked by a per-type limit — stop tool use so the loop
        // cannot spin forever issuing calls that will never run.
        if to_run.is_empty() {
            self.history.push(Message::system(
                "All requested tools are over their configured limits. \
                 Synthesize the final answer now.",
            ));
            return Ok(LoopState::Synthesizing);
        }

        Ok(LoopState::Thinking)
    }

    async fn synthesizing(&mut self) -> Result<LoopState> {
        self.progress.synthesizing();

        self.history.push(Message::user(
            "Tool budget exhausted. Synthesize the best answer from the research gathered so far.",
        ));

        let response = self.call_model(false).await?;
        let parsed = parse_response(response);
        self.history.push(parsed.assistant);

        self.progress.thinking(&parsed.reasoning, &parsed.text);

        if !parsed.tool_calls.is_empty() {
            tracing::warn!(
                count = parsed.tool_calls.len(),
                "model returned tool calls during synthesis; ignoring"
            );
        }

        Ok(LoopState::Done(parsed.text))
    }

    async fn call_model(
        &self,
        with_tools: bool,
    ) -> Result<CompletionResponse<M::Response>> {
        let tool_defs = if with_tools {
            self.toolset
                .get_tool_definitions()
                .await
                .map_err(toolset_error)?
        } else {
            Vec::new()
        };

        let tool_choice = if with_tools {
            ToolChoice::Auto
        } else {
            ToolChoice::None
        };

        let (prior_history, prompt) = split_history(&self.history)?;

        let request = self
            .model
            .completion_request(prompt)
            .preamble(self.preamble.clone())
            .messages(prior_history)
            .tools(tool_defs)
            .tool_choice(tool_choice)
            .build();

        self.model.completion(request).await.map_err(AgentError::from)
    }

    async fn execute_concurrent(&self, calls: &[ToolCall]) -> Result<Vec<Message>> {
        let mut futures = FuturesUnordered::new();

        for call in calls {
            let toolset = Arc::clone(&self.toolset);
            let call = call.clone();
            let progress = self.progress.clone();
            progress.tool_started(&call);

            futures.push(async move {
                let name = call.function.name.clone();
                let args = serde_json::to_string(&call.function.arguments)
                    .unwrap_or_else(|_| call.function.arguments.to_string());
                let output = toolset
                    .call(&name, args)
                    .await
                    .unwrap_or_else(|e| format!("tool error: {e}"));

                progress.tool_finished(&call, &output);

                Message::tool_result_with_call_id(
                    call.id.clone(),
                    call.call_id.clone(),
                    output,
                )
            });
        }

        let mut messages = Vec::with_capacity(calls.len());
        while let Some(message) = futures.next().await {
            messages.push(message);
        }

        Ok(messages)
    }
}

/// Builds a synthetic tool_result telling the model a per-tool-type limit was hit, keyed to
/// the original tool call so providers that require a result for every call stay consistent.
fn limit_reached_message(call: &ToolCall, note: &str) -> Message {
    Message::tool_result_with_call_id(call.id.clone(), call.call_id.clone(), note.to_string())
}

fn split_history(history: &[Message]) -> Result<(Vec<Message>, Message)> {
    if history.is_empty() {
        return Err(AgentError::Tool(
            "cannot call model with empty history".into(),
        ));
    }

    if history.len() == 1 {
        return Ok((Vec::new(), history[0].clone()));
    }

    let split_at = history.len() - 1;
    Ok((history[..split_at].to_vec(), history[split_at].clone()))
}

struct ParsedResponse {
    assistant: Message,
    text: String,
    reasoning: String,
    tool_calls: Vec<ToolCall>,
}

fn parse_response<M>(response: CompletionResponse<M>) -> ParsedResponse {
    let mut text_parts = Vec::new();
    let mut reasoning_parts = Vec::new();
    let mut tool_calls = Vec::new();

    for content in response.choice.iter() {
        match content {
            AssistantContent::Text(text) => text_parts.push(text.text().to_string()),
            AssistantContent::ToolCall(call) => tool_calls.push(call.clone()),
            AssistantContent::Reasoning(reasoning) => {
                let reasoning_text = reasoning.display_text();
                if !reasoning_text.is_empty() {
                    reasoning_parts.push(reasoning_text);
                }
            }
            AssistantContent::Image(_) => {}
        }
    }

    ParsedResponse {
        assistant: Message::Assistant {
            id: response.message_id,
            content: response.choice,
        },
        text: text_parts.join("\n"),
        reasoning: reasoning_parts.join("\n"),
        tool_calls,
    }
}

fn toolset_error(error: ToolSetError) -> AgentError {
    AgentError::Tool(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rig::completion::{CompletionError, CompletionRequest, Usage};
    use rig::message::{Text, ToolCall, ToolFunction};
    use rig::OneOrMany;
    use std::future;

    #[derive(Clone)]
    struct MockModel {
        responses: std::sync::Arc<std::sync::Mutex<Vec<CompletionResponse<()>>>>,
    }

    impl MockModel {
        fn new(responses: Vec<CompletionResponse<()>>) -> Self {
            Self {
                responses: std::sync::Arc::new(std::sync::Mutex::new(responses)),
            }
        }
    }

    impl CompletionModel for MockModel {
        type Response = ();
        type StreamingResponse = ();
        type Client = ();

        fn make(_client: &Self::Client, _model: impl Into<String>) -> Self {
            unreachable!("mock model is constructed directly")
        }

        fn completion(
            &self,
            _request: CompletionRequest,
        ) -> impl future::Future<Output = std::result::Result<CompletionResponse<()>, CompletionError>>
        + Send {
            let responses = std::sync::Arc::clone(&self.responses);
            async move {
                let mut guard = responses.lock().expect("mock responses lock");
                if guard.is_empty() {
                    Err(CompletionError::ProviderError(
                        "no mock responses left".into(),
                    ))
                } else {
                    Ok(guard.remove(0))
                }
            }
        }

        fn stream(
            &self,
            _request: CompletionRequest,
        ) -> impl future::Future<
            Output = std::result::Result<
                rig::streaming::StreamingCompletionResponse<()>,
                CompletionError,
            >,
        > + Send {
            async {
                Err(CompletionError::ProviderError(
                    "streaming not supported in mock".into(),
                ))
            }
        }
    }

    fn text_response(text: &str) -> CompletionResponse<()> {
        CompletionResponse {
            choice: OneOrMany::one(AssistantContent::Text(Text::from(text))),
            usage: Usage::new(),
            raw_response: (),
            message_id: None,
        }
    }

    #[test]
    fn split_history_keeps_last_message_as_prompt() {
        let history = vec![
            Message::user("first"),
            Message::user("second"),
        ];
        let (prior, prompt) = split_history(&history).unwrap();
        assert_eq!(prior.len(), 1);
        assert!(matches!(prompt, Message::User { .. }));
    }

    fn tool_call_response(id: &str, name: &str, args: serde_json::Value) -> CompletionResponse<()> {
        CompletionResponse {
            choice: OneOrMany::one(AssistantContent::ToolCall(ToolCall::new(
                id.to_string(),
                ToolFunction::new(name.to_string(), args),
            ))),
            usage: Usage::new(),
            raw_response: (),
            message_id: None,
        }
    }

    #[tokio::test]
    async fn run_executes_tools_then_completes() {
        let model = MockModel::new(vec![
            tool_call_response(
                "call-1",
                "web_search",
                serde_json::json!({"query": "rust async", "limit": 3}),
            ),
            text_response("synthesized answer"),
        ]);
        let toolset = ToolSet::builder()
            .static_tool(crate::tools::WebSearchTool::new(std::sync::Arc::new(
                StubSearch,
            )))
            .build();
        let mut agent = ResearchAgent::new(model, toolset, 5);

        let answer = agent.run("test question").await.unwrap();
        assert_eq!(answer, "synthesized answer");
    }

    #[tokio::test]
    async fn run_forces_synthesis_when_budget_exhausted() {
        let model = MockModel::new(vec![
            tool_call_response(
                "call-1",
                "web_search",
                serde_json::json!({"query": "first"}),
            ),
            text_response("budget exhausted synthesis"),
        ]);
        let toolset = ToolSet::builder()
            .static_tool(crate::tools::WebSearchTool::new(std::sync::Arc::new(
                StubSearch,
            )))
            .build();
        let mut agent = ResearchAgent::new(model, toolset, 1);

        let answer = agent.run("test question").await.unwrap();
        assert_eq!(answer, "budget exhausted synthesis");
    }

    #[tokio::test]
    async fn enforces_max_searches_across_a_turn() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let two_searches = CompletionResponse {
            choice: OneOrMany::many(vec![
                AssistantContent::ToolCall(ToolCall::new(
                    "call-1".to_string(),
                    ToolFunction::new(
                        "web_search".to_string(),
                        serde_json::json!({"query": "first", "limit": 3}),
                    ),
                )),
                AssistantContent::ToolCall(ToolCall::new(
                    "call-2".to_string(),
                    ToolFunction::new(
                        "web_search".to_string(),
                        serde_json::json!({"query": "second", "limit": 3}),
                    ),
                )),
            ])
            .expect("two tool calls"),
            usage: Usage::new(),
            raw_response: (),
            message_id: None,
        };

        let model = MockModel::new(vec![two_searches, text_response("done")]);
        let counter = std::sync::Arc::new(AtomicUsize::new(0));
        let toolset = ToolSet::builder()
            .static_tool(crate::tools::WebSearchTool::new(std::sync::Arc::new(
                CountingSearch {
                    calls: std::sync::Arc::clone(&counter),
                },
            )))
            .build();

        let mut agent = ResearchAgent::new(model, toolset, 20);
        agent.set_tool_limits(1, 0);

        let answer = agent.run("test question").await.unwrap();
        assert_eq!(answer, "done");
        assert_eq!(counter.load(Ordering::SeqCst), 1, "only one search should run");
    }

    #[tokio::test]
    async fn run_completes_on_text_only_response() {
        let model = MockModel::new(vec![text_response("final answer")]);
        let toolset = ToolSet::default();
        let mut agent = ResearchAgent::new(model, toolset, 5);

        let answer = agent.run("test question").await.unwrap();
        assert_eq!(answer, "final answer");
    }

    struct StubSearch;

    #[async_trait::async_trait]
    impl crate::tools::SearchProvider for StubSearch {
        async fn search(
            &self,
            _query: &str,
            _limit: usize,
        ) -> crate::Result<crate::tools::SearchResponse> {
            Ok(crate::tools::SearchResponse {
                hits: vec![crate::tools::SearchHit {
                    title: "Stub".into(),
                    url: "https://example.com".into(),
                    snippet: "stub result".into(),
                }],
                cached_until: None,
            })
        }
    }

    struct CountingSearch {
        calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    #[async_trait::async_trait]
    impl crate::tools::SearchProvider for CountingSearch {
        async fn search(
            &self,
            _query: &str,
            _limit: usize,
        ) -> crate::Result<crate::tools::SearchResponse> {
            self.calls
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(crate::tools::SearchResponse {
                hits: Vec::new(),
                cached_until: None,
            })
        }
    }
}
