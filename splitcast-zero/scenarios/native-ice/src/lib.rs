//! Native ICE scenario runtime and independent diagnostic policy.
mod lifecycle;
mod journal;
mod runtime;
pub use runtime::run_diagnostic;
