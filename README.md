# deep-research

A Rust deep-research agent with explicit `max_tool_calls` budgeting, built on [rig](https://rig.rs) with an OpenAI-compatible API for local tool-calling LLMs.

## Features

- Enum-based think → tool → observe loop with budget enforcement in the driver
- Soft warning at ~20% budget remaining, forced synthesis at 100%
- Concurrent tool execution with upfront budget reservation
- `web_search` via SearXNG (Docker, preferred) or Brave / Serper / SerpAPI fallback
- SQLite-backed search result cache (`~/.config/deep-research/cache/search.db`)
- SQLite-backed fetched page cache (`~/.config/deep-research/cache/content.db`)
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
| `search.providers` | Search providers tried in order (`searxng`, `brave`, `serp`, `serper`) | `searxng`, `serp` |
| `search.searxng.host` | Remote SearXNG base URL (skips local Docker when set) | empty |
| `search.searxng.startup_timeout_secs` | Wait for SearXNG `/healthz` before trying next provider | `30` |
| `search.searxng.max_search_results` | Max results per SearXNG query | `10` |
| `search.searxng.max_searches` | Max `web_search` calls per run when using SearXNG | `10` |
| `search.brave.api_key` | Brave Search API key | — |
| `search.brave.max_search_results` | Max results per Brave query | `10` |
| `search.brave.max_searches` | Max `web_search` calls per run when using Brave | `10` |
| `search.serp.api_key` | SerpAPI key | — |
| `search.serp.max_search_results` | Max results per SerpAPI query | `10` |
| `search.serp.max_searches` | Max `web_search` calls per run when using SerpAPI | `10` |
| `search.serper.api_key` | Serper API key | — |
| `search.serper.max_search_results` | Max results per Serper query | `10` |
| `search.serper.max_searches` | Max `web_search` calls per run when using Serper | `10` |
| `agent.max_tool_calls` | Hard tool-call budget | `20` |
| `agent.max_url_reads` | Max `fetch_url` calls per run | `20` |
| `fetch.timeout_secs` | Per-fetch timeout | `30` |
| `fetch.max_bytes` | Max fetch body size | `2000000` |
| `cache.search.enabled` | Cache web search results | `true` |
| `cache.search.min_ttl_secs` | Minimum search cache TTL (seconds) | `900` (15 min) |
| `cache.search.max_ttl_secs` | Maximum search cache TTL (seconds) | `86400` (24 h) |
| `cache.content.enabled` | Cache fetched page content | `true` |
| `cache.content.min_ttl_secs` | Minimum content cache TTL (seconds) | `3600` (1 h) |
| `cache.content.max_ttl_secs` | Maximum content cache TTL (seconds) | `604800` (7 d) |
| `cache.url_errors.enabled` | Remember failed URL fetches and skip retries | `true` |
| `cache.url_errors.ttl_secs` | Per-error-code TTL overrides (see below) | see defaults |
| `cache.url_errors.domains.enabled` | Blacklist domains after repeated fetch failures | `true` |
| `cache.url_errors.domains.error_threshold` | Errors on a domain before blacklisting | `3` |
| `cache.url_errors.domains.blacklist_ttl_secs` | How long a blacklisted domain is skipped | `604800` (7 d) |

`max_searches` and `max_url_reads` are enforced per run inside the agent loop: once the cap is reached the corresponding tool calls are rejected with a note back to the model so it synthesizes from what it already has. `max_searches` is taken from whichever provider is active for the run. These caps are independent of the shared `agent.max_tool_calls` budget.

### Agent prompts

System and loop prompts live as plain-text files under `assets/prompts/` in the repository. On first run, deep-research copies any missing files into `{config_dir}/prompts/` (alongside `config.yml`). Edit the files in that directory to customize agent behavior without recompiling.

| File | Purpose |
|---|---|
| `preamble.txt` | Main system prompt sent with every model call |
| `budget_warning.txt` | Injected when ~20% of tool budget remains (`{remaining}`) |
| `tool_budget_dropped.txt` | When pending tool calls are skipped (`{dropped}`) |
| `tool_limits_exhausted.txt` | When all requested tools hit per-type limits |
| `synthesize.txt` | User message forcing final synthesis |
| `search_limit_reached.txt` | Tool result when `max_searches` is hit (`{max_searches}`) |
| `url_read_limit_reached.txt` | Tool result when `max_url_reads` is hit (`{max_url_reads}`) |

To reset a prompt to the shipped default, delete its file from `{config_dir}/prompts/` and run deep-research again.

Search cache TTL is computed per query from result coverage and freshness keywords, then clamped between min and max. Cache files live under `{config_dir}/cache/search.db` (alongside `config.yml`). Only non-empty result sets are cached — empty responses (transient backend rate-limits, CAPTCHAs, or engines not yet warmed up) are never cached, so they are retried on the next query rather than being pinned for the whole TTL window.

Content cache TTL is computed per URL from content richness (character count), format (PDFs score higher), and freshness signals in the URL or body, then clamped between min and max. Cached pages live under `{config_dir}/cache/content.db`. Failed fetches are never cached there.

Failed URL fetches are recorded in `{config_dir}/cache/urls.db` with a TTL chosen from `cache.url_errors.ttl_secs` based on the error type (HTTP status, `timeout`, `connection`, `oversize`, `extraction`, or `validation`). Use `4xx` / `5xx` as fallbacks for unlisted status codes. Cached failures are returned immediately on retry until they expire; a successful fetch clears the error entry.

When `cache.url_errors.domains` is enabled, repeated failures on the same domain are counted in the same database. After `error_threshold` errors, the entire domain is blacklisted for `blacklist_ttl_secs` and all URLs on that host are skipped. A successful fetch from the domain clears its error count and blacklist entry.

When `searxng` appears in `search.providers`, deep-research tries it first (in list order). If `search.searxng.host` is set, that remote instance is used and no local Docker container is started. Otherwise it starts a local SearXNG instance via Docker: on first run it creates `{config_dir}/searxng/data/` and `{config_dir}/searxng/config/` owned by your user, copies bundled `settings.yml` into the config directory if missing, and runs a foreground `docker run --rm --name searxng-deep-research --user <uid>:<gid>` container mapped to the first available port from `8888`. Any pre-existing container with that name is force-removed before starting. The container is never detached: it runs for the lifetime of the research session and is force-removed automatically when deep-research exits (even if the client process is killed). Searches are issued as `POST` requests to `/search` with a form-encoded body (`format=json`). Use `deep-research search` to start SearXNG alone; if `search.searxng.host` is set, that command prints the host URL and exits. Otherwise it prints the web UI URL and waits for Esc or Ctrl+C. It polls `/healthz` until ready or `search.searxng.startup_timeout_secs` elapses, then tries the next provider in `search.providers`. Search query parameters (`language`, `safesearch`, etc.) for local Docker are read from the deployed SearXNG `settings.yml`; remote hosts use defaults. If no provider in the list is available, the program exits with an error.

Use `--config /path/to/config.yml` to load a non-default config file.

Works with LM Studio, vLLM, llama.cpp server, Ollama OpenAI shim, and other `/v1/chat/completions` providers.

## Usage

```bash
# Default `query` command — these are equivalent:
cargo run -- "What are the latest developments in Rust async runtimes?"
cargo run -- query "What are the latest developments in Rust async runtimes?"

# Start a standalone SearXNG instance (Esc or Ctrl+C to stop)
cargo run -- search

# Show SearXNG/Docker setup diagnostics
cargo run -- --verbose query "your question"
cargo run -- search --verbose
```

By default, `query` opens an interactive TUI showing live search/read activity and the final answer. Use `--quiet` for non-interactive stdout output (e.g. scripts).

### TUI controls

| Key | Action |
|---|---|
| `↑` / `↓` or `j` / `k` | Scroll main content (activity while running, answer when done) |
| `Shift+J` / `Shift+K` | Scroll sources panel (searches and URLs read) |
| `Esc` | Exit confirmation; press `Esc` again to quit |
| `Ctrl+S` | Save results to a markdown file (after research completes) |

CLI overrides:

```bash
cargo run -- query \
  --model my-local-model \
  --max-tool-calls 15 \
  --search-provider brave \
  "Your research question"
```

Write the answer to a markdown file (creates parent directories; if the file already exists, a UTC timestamp is inserted before the extension):

```bash
cargo run -- query --output-file research.md "Your research question"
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
let (mut agent, _, _searxng) = build_agent(&config, false).await?;
let answer = agent.run("Your question").await?;
```
