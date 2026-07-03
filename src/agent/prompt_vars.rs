use crate::config::{search_provider_display_name, Config};
use std::collections::HashMap;

/// Builds dot-path prompt variables for `{config.openai.model}`-style placeholders.
pub fn build_prompt_vars(config: &Config, search_provider: &str) -> HashMap<String, String> {
    let mut vars = HashMap::new();

    insert(&mut vars, "openai.base_url", &config.openai_base_url);
    insert(&mut vars, "openai.api_key", &mask_secret(&config.openai_api_key));
    insert(&mut vars, "openai.model", &config.openai_model);
    insert(
        &mut vars,
        "openai.provider",
        config.openai_provider.as_str(),
    );

    insert_bool(&mut vars, "persistence.enabled", config.persistence.enabled);
    insert(
        &mut vars,
        "persistence.path",
        &config
            .persistence
            .path
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_default(),
    );

    let providers = config
        .search
        .providers
        .iter()
        .map(|provider| provider.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    insert(&mut vars, "search.providers", &providers);

    let searxng = &config.search.searxng;
    insert(
        &mut vars,
        "search.searxng.host",
        searxng.host.as_deref().unwrap_or(""),
    );
    insert(
        &mut vars,
        "search.searxng.startup_timeout_secs",
        searxng.startup_timeout_secs,
    );
    insert(
        &mut vars,
        "search.searxng.max_search_results",
        searxng.max_search_results,
    );
    insert(&mut vars, "search.searxng.max_searches", searxng.max_searches);
    insert(&mut vars, "search.searxng.format", searxng.format.as_str());
    insert(&mut vars, "search.searxng.delay", searxng.delay);

    insert_api_provider(&mut vars, "search.brave", &config.search.brave);
    insert_api_provider(&mut vars, "search.serp", &config.search.serp);
    insert_api_provider(&mut vars, "search.serper", &config.search.serper);

    insert_resolved_search(&mut vars, config, search_provider);

    insert(&mut vars, "agent.max_tool_calls", config.max_tool_calls);
    insert(&mut vars, "agent.max_url_reads", config.max_url_reads);

    insert(
        &mut vars,
        "fetch.timeout_secs",
        config.fetch_timeout.as_secs(),
    );
    insert(&mut vars, "fetch.max_bytes", config.fetch_max_bytes);

    insert_bool(
        &mut vars,
        "cache.search.enabled",
        config.search_cache.enabled,
    );
    insert(
        &mut vars,
        "cache.search.min_ttl_secs",
        config.search_cache.min_ttl.as_secs(),
    );
    insert(
        &mut vars,
        "cache.search.max_ttl_secs",
        config.search_cache.max_ttl.as_secs(),
    );

    insert_bool(
        &mut vars,
        "cache.content.enabled",
        config.content_cache.enabled,
    );
    insert(
        &mut vars,
        "cache.content.min_ttl_secs",
        config.content_cache.min_ttl.as_secs(),
    );
    insert(
        &mut vars,
        "cache.content.max_ttl_secs",
        config.content_cache.max_ttl.as_secs(),
    );

    insert_bool(
        &mut vars,
        "cache.url_errors.enabled",
        config.url_error_cache.enabled,
    );
    insert(
        &mut vars,
        "cache.url_errors.ttl_secs.default",
        config.url_error_cache.ttl.default_ttl.as_secs(),
    );
    for (code, ttl) in &config.url_error_cache.ttl.by_code {
        insert(
            &mut vars,
            &format!("cache.url_errors.ttl_secs.{code}"),
            ttl.as_secs(),
        );
    }

    insert_bool(
        &mut vars,
        "cache.url_errors.domains.enabled",
        config.url_error_cache.domains.enabled,
    );
    insert(
        &mut vars,
        "cache.url_errors.domains.error_threshold",
        config.url_error_cache.domains.error_threshold,
    );
    insert(
        &mut vars,
        "cache.url_errors.domains.blacklist_ttl_secs",
        config.url_error_cache.domains.blacklist_ttl.as_secs(),
    );

    vars
}

fn insert_resolved_search(
    vars: &mut HashMap<String, String>,
    config: &Config,
    search_provider: &str,
) {
    let (max_search_results, max_searches) = config.search.limits_for_label(search_provider);

    insert(vars, "search.resolved.provider", search_provider);
    insert(
        vars,
        "search.resolved.provider_display_name",
        search_provider_display_name(search_provider),
    );
    insert(
        vars,
        "search.resolved.max_search_results",
        max_search_results,
    );
    insert(vars, "search.resolved.max_searches", max_searches);

    match search_provider {
        "searxng" => {
            let searxng = &config.search.searxng;
            insert(
                vars,
                "search.resolved.host",
                searxng.host.as_deref().unwrap_or(""),
            );
            insert(
                vars,
                "search.resolved.startup_timeout_secs",
                searxng.startup_timeout_secs,
            );
            insert(vars, "search.resolved.format", searxng.format.as_str());
            insert(vars, "search.resolved.delay", searxng.delay);
        }
        "brave" => insert_resolved_api_provider(vars, &config.search.brave),
        "serp" => insert_resolved_api_provider(vars, &config.search.serp),
        "serper" => insert_resolved_api_provider(vars, &config.search.serper),
        _ => {}
    }
}

fn insert_api_provider(
    vars: &mut HashMap<String, String>,
    prefix: &str,
    provider: &crate::config::ApiProviderConfig,
) {
    insert(
        vars,
        &format!("{prefix}.api_key"),
        &mask_secret(provider.api_key.as_deref().unwrap_or("")),
    );
    insert(
        vars,
        &format!("{prefix}.max_search_results"),
        provider.max_search_results,
    );
    insert(vars, &format!("{prefix}.max_searches"), provider.max_searches);
    insert_bool(
        vars,
        &format!("{prefix}.api_key_configured"),
        provider.api_key.is_some(),
    );
}

fn insert_resolved_api_provider(
    vars: &mut HashMap<String, String>,
    provider: &crate::config::ApiProviderConfig,
) {
    insert_bool(
        vars,
        "search.resolved.api_key_configured",
        provider.api_key.is_some(),
    );
}

fn insert(vars: &mut HashMap<String, String>, key: &str, value: impl ToString) {
    vars.insert(format!("config.{key}"), value.to_string());
}

fn insert_bool(vars: &mut HashMap<String, String>, key: &str, value: bool) {
    insert(vars, key, value);
}

fn mask_secret(value: &str) -> String {
    if value.is_empty() {
        String::new()
    } else {
        "[redacted]".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SearchProviderId;

    fn sample_config() -> (tempfile::TempDir, Config) {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("config.yml");
        std::fs::write(
            &path,
            r#"
openai:
  model: test-model
search:
  providers:
    - searxng
  searxng:
    max_search_results: 7
    max_searches: 4
agent:
  max_tool_calls: 20
  max_url_reads: 15
"#,
        )
        .unwrap();

        let config = Config::load_from(&path).unwrap();
        (dir, config)
    }

    #[test]
    fn exposes_config_and_resolved_search_values() {
        let (_dir, config) = sample_config();
        let vars = build_prompt_vars(&config, "searxng");

        assert_eq!(vars["config.openai.model"], "test-model");
        assert_eq!(vars["config.agent.max_tool_calls"], "20");
        assert_eq!(vars["config.agent.max_url_reads"], "15");
        assert_eq!(vars["config.search.resolved.max_searches"], "4");
        assert_eq!(vars["config.search.resolved.max_search_results"], "7");
        assert_eq!(vars["config.search.resolved.provider"], "searxng");
    }

    #[test]
    fn resolved_values_follow_active_provider() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("config.yml");
        std::fs::write(
            &path,
            r#"
openai:
  model: test-model
search:
  providers:
    - serper
  serper:
    api_key: secret
    max_search_results: 12
    max_searches: 6
agent:
  max_tool_calls: 20
"#,
        )
        .unwrap();

        let config = Config::load_from(&path).unwrap();
        let vars = build_prompt_vars(&config, "serper");

        assert_eq!(vars["config.search.resolved.provider"], "serper");
        assert_eq!(vars["config.search.resolved.max_searches"], "6");
        assert_eq!(vars["config.search.resolved.max_search_results"], "12");
        assert_eq!(vars["config.search.resolved.api_key_configured"], "true");
        assert_eq!(vars["config.search.serper.api_key"], "[redacted]");
    }

    #[test]
    fn lists_configured_providers() {
        let (_dir, config) = sample_config();
        let vars = build_prompt_vars(&config, "searxng");
        assert_eq!(vars["config.search.providers"], "searxng");
    }

    #[test]
    fn provider_list_uses_config_order() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("config.yml");
        std::fs::write(
            &path,
            r#"
openai:
  model: test-model
search:
  providers:
    - searxng
    - serp
  serp:
    api_key: key
agent:
  max_tool_calls: 20
"#,
        )
        .unwrap();

        let config = Config::load_from(&path).unwrap();
        let vars = build_prompt_vars(&config, "searxng");
        assert_eq!(vars["config.search.providers"], "searxng, serp");
        assert_eq!(config.search.providers[1], SearchProviderId::Serp);
    }
}
