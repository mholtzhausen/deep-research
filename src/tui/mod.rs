mod app;
mod markdown;
mod save_dialog;

pub use app::{run, PersistenceSettings, ResearchLimits, TuiOutcome};
pub use markdown::markdown_to_lines;
