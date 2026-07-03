pub const DEFAULT_CONFIG_TEMPLATE: &str = r#"# deep-research configuration
# Edit this file, then re-run deep-research.

openai:
  base_url: http://localhost:1234/v1
  api_key: ""
  model: "" # required — set your model name
  provider: openai # [ lms, openai ]

persistence:
  enabled: false
  path: "" # optional default save folder

search:
  providers:
    - searxng
    - serp
  searxng:
    host: ""
    startup_timeout_secs: 30
    max_search_results: 10
    max_searches: 10
    format: json
    delay: 1
  brave:
    api_key: ""
    max_search_results: 10
    max_searches: 10
  serp:
    api_key: ""
    max_search_results: 10
    max_searches: 10
  serper:
    api_key: ""
    max_search_results: 10
    max_searches: 10

agent:
  max_tool_calls: 20
  max_url_reads: 20

fetch:
  timeout_secs: 30
  max_bytes: 2000000

cache:
  search:
    enabled: true
    min_ttl_secs: 900
    max_ttl_secs: 86400
  content:
    enabled: true
    min_ttl_secs: 3600
    max_ttl_secs: 604800
  url_errors:
    enabled: true
    ttl_secs:
      default: 3600
      "404": 86400
      "403": 604800
      "429": 7200
      "4xx": 21600
      "5xx": 900
      timeout: 1800
      connection: 600
      oversize: 3600
      extraction: 3600
      validation: 604800
    domains:
      enabled: true
      error_threshold: 3
      blacklist_ttl_secs: 604800
"#;
