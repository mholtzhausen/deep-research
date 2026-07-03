# deep-research

A Rust deep-research agent with explicit `max_tool_calls` budgeting, built on [rig](https://rig.rs) with an OpenAI-compatible API for local tool-calling LLMs.

## Features

- Enum-based think → tool → observe loop with budget enforcement in the driver
- Soft warning at ~20% budget remaining, forced synthesis at 100%
- Concurrent tool execution with upfront budget reservation
- `web_search` via Brave or Serper
- SQLite-backed search result cache (`~/.config/deep-research/cache/search.db`)
- `fetch_url` with HTML-to-text extraction
- Interactive TUI (ratatui) for live progress and results; use `--quiet` for plain stdout
- Markdown answer export via `--output-file` or `Ctrl+S` in the TUI

## Setup

On first run, deep-research creates `~/.config/deep-research/config.yml` with defaults if it does not exist. Edit that file with your model endpoint and search API key.

You can also copy the example config:

```bash
mkdir -p ~/.config/deep-research
cp config.example.yml ~/.config/deep-research/config.yml
# Edit ~/.config/deep-research/config.yml
```

### Configuration file

| Key | Description | Default |
|---|---|---|
| `openai.base_url` | OpenAI-compatible endpoint | `http://localhost:1234/v1` |
| `openai.api_key` | API key (dummy ok for local) | empty |
| `openai.model` | Model name | **required** |
| `search.provider` | `brave`, `serp`, or `serper` | `serp` |
| `search.brave_api_key` | Brave Search API key | — |
| `search.serp_api_key` | SerpAPI key | — |
| `search.serper_api_key` | Serper API key | — |
| `agent.max_tool_calls` | Hard tool-call budget | `20` |
| `fetch.timeout_secs` | Per-fetch timeout | `30` |
| `fetch.max_bytes` | Max fetch body size | `2000000` |
| `cache.search.enabled` | Cache web search results | `true` |
| `cache.search.min_ttl_secs` | Minimum search cache TTL (seconds) | `900` (15 min) |
| `cache.search.max_ttl_secs` | Maximum search cache TTL (seconds) | `86400` (24 h) |

Search cache TTL is computed per query from result coverage and freshness keywords, then clamped between min and max. Cache files live under `{config_dir}/cache/search.db` (alongside `config.yml`).

Use `--config /path/to/config.yml` to load a non-default config file.

Works with LM Studio, vLLM, llama.cpp server, Ollama OpenAI shim, and other `/v1/chat/completions` providers.

## Usage

```bash
cargo run -- "What are the latest developments in Rust async runtimes?"
```

By default, deep-research opens an interactive TUI showing live search/read activity and the final answer. Use `--quiet` for non-interactive stdout output (e.g. scripts).

### TUI controls

| Key | Action |
|---|---|
| `↑` / `↓` or `j` / `k` | Scroll main content (activity while running, answer when done) |
| `Shift+J` / `Shift+K` | Scroll sources panel (searches and URLs read) |
| `Esc` | Exit confirmation; press `Esc` again to quit |
| `Ctrl+S` | Save results to a markdown file (after research completes) |

CLI overrides:

```bash
cargo run -- \
  --model my-local-model \
  --max-tool-calls 15 \
  --search-provider brave \
  "Your research question"
```

Write the answer to a markdown file (creates parent directories; if the file already exists, a UTC timestamp is inserted before the extension):

```bash
cargo run -- --output-file research.md "Your research question"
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
make test
# or: cargo test
```

Unit tests cover budget math, HTML extraction, search response parsing, and loop transitions with a mock completion model. No live API calls in CI.

## Library usage

```rust
use deep_research::{build_agent, Config};

let config = Config::load()?;
let mut agent = build_agent(&config)?;
let answer = agent.run("Your question").await?;
```
