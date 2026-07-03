use thiserror::Error;

#[derive(Debug, Error)]
pub enum AgentError {
    #[error("configuration error: {0}")]
    Config(String),

    #[error("completion error: {0}")]
    Completion(#[from] rig::completion::CompletionError),

    #[error("tool error: {0}")]
    Tool(String),

    #[error("search error: {0}")]
    Search(String),

    #[error("fetch error: {0}")]
    Fetch(String),

    #[error("cache error: {0}")]
    Cache(String),

    #[error("output error: {0}")]
    Output(String),

    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, AgentError>;
