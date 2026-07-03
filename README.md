# deep-research

A Rust deep-research agent with explicit `max_tool_calls` budgeting, built on [rig](https://rig.rs) with an OpenAI-compatible API for local tool-calling LLMs.

## Features

- Enum-based think → tool → observe loop with budget enforcement in the driver
- Soft warning at ~20% budget remaining, forced synthesis at 100%
- Concurrent tool execution with upfront budget reservation
- `web_search` via Brave or Serper
- `fetch_url` with HTML-to-text extraction

## Setup

```bash
cp .env.example .env
# Edit .env with your model endpoint and search API key
```

### Environment variables

| Variable | Description | Default |
|---|---|---|
| `OPENAI_BASE_URL` | OpenAI-compatible endpoint | `http://localhost:1234/v1` |
| `OPENAI_API_KEY` | API key (dummy ok for local) | empty |
| `OPENAI_MODEL` | Model name | **required** |
| `SEARCH_PROVIDER` | `brave` or `serper` | `serper` |
| `BRAVE_API_KEY` | Brave Search API key | — |
| `SERPER_API_KEY` | Serper API key | — |
| `MAX_TOOL_CALLS` | Hard tool-call budget | `20` |
| `FETCH_TIMEOUT_SECS` | Per-fetch timeout | `30` |
| `FETCH_MAX_BYTES` | Max fetch body size | `2000000` |

Works with LM Studio, vLLM, llama.cpp server, Ollama OpenAI shim, and other `/v1/chat/completions` providers.

## Usage

```bash
cargo run -- "What are the latest developments in Rust async runtimes?"
```

CLI overrides:

```bash
cargo run -- \
  --model my-local-model \
  --max-tool-calls 15 \
  --search-provider brave \
  "Your research question"
```

## Architecture

```mermaid
stateDiagram-v2
    direction LR
    Thinking --> ExecutingTools: model returns tool_use
    Thinking --> Synthesizing: budget exhausted
    Thinking --> Done: model returns text only
    ExecutingTools --> Thinking: tool results appended
    Synthesizing --> Done: forced no-tools turn
```

Budget is reserved in the loop driver before concurrent tool dispatch — not via per-tool atomics.

## Tests

```bash
cargo test
```

Unit tests cover budget math, HTML extraction, search response parsing, and loop transitions with a mock completion model. No live API calls in CI.

## Library usage

```rust
use deep_research::{build_agent, Config};

let config = Config::from_env()?;
let mut agent = build_agent(&config)?;
let answer = agent.run("Your question").await?;
```
