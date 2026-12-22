//! Output rendering.
//!
//! A renderer turns a format-agnostic `ExecutionReport` into one concrete output
//! format. The CLI layer owns choosing which renderer runs for a given invocation;
//! the runner (`evaluator`, `executor`) never depends on this module and knows
//! nothing about output formats.
//!
//! Today there are two renderers, [`human::HumanRenderer`] and [`json::JsonRenderer`].
//! Future formats (`ndjson`, `junit`, `tap`, github annotations, ...) are added as new
//! `OutputRenderer` implementations here, without changing how the report is produced.

pub mod human;
pub mod json;

use reportage_core::result::ExecutionReport;

/// `count` followed by `noun`, in the plural unless `count` is 1.
pub fn counted(count: usize, noun: &str) -> String {
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {noun}{plural}")
}

/// Produces one concrete output format from an `ExecutionReport`.
pub trait OutputRenderer {
    fn render(
        &self,
        report: &ExecutionReport,
        manifest: serde_json::Value,
        run_dir: &std::path::Path,
    );
}
