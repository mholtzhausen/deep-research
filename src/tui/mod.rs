mod app;
mod markdown;

pub use app::{run, TuiOutcome};
pub use markdown::markdown_to_lines;
