//! Foreground Splitcast Zero session runtime.
mod lifecycle;
mod journal;
mod runtime;
mod recorder;
mod capture;
mod bundle;
mod remote;
pub use runtime::{MAX_SECONDS, Mode, run};
