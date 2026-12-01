//! Native ICE scenario runtime and independent diagnostic policy.
mod lifecycle;
mod journal;
mod runtime;
mod recorder;
pub use runtime::{run_diagnostic, run_diagnostic_with_stop, run_diagnostic_for, run_recorded_diagnostic};
