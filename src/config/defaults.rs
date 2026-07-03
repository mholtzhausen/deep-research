pub const DEFAULT_CONFIG_TEMPLATE: &str = r#"# deep-research configuration
# Edit this file, then re-run deep-research.

openai:
  base_url: http://localhost:1234/v1
  api_key: ""
  model: "" # required — set your model name

searxng:
  prefer_searxng: true
  startup_timeout_secs: 30
  max_search_results: 10
  max_searches: 10

search:
  provider: serp # brave | serp | serper
  brave_api_key: ""
  serp_api_key: ""
  serper_api_key: ""

agent:
  max_tool_calls: 20

fetch:
  timeout_secs: 30
  max_bytes: 2000000

cache:
  search:
    enabled: true
    min_ttl_secs: 900
    max_ttl_secs: 86400
"#;
