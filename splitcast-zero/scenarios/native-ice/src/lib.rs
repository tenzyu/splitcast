//! Splitcast Zero foreground application.
//! All resource lifecycle management belongs to the independent reactive crate.
mod session;
pub use session::{MAX_SECONDS, MAX_PRODUCT_SECONDS, Mode, Profile, ProductionBackend, run, run_local};
