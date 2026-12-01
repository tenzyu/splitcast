//! Native ICE scenario runtime and independent diagnostic policy.
mod lifecycle;
mod journal;
mod runtime;
pub use runtime::{run_diagnostic, run_diagnostic_with_stop, run_diagnostic_for};
