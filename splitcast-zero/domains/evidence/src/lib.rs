//! Run identity and evidence schema shared by native components.
mod closing;
pub use closing::{Closing, DrainPermit};
mod directory;
mod profile;
mod report;
pub mod lifecycle;
pub use directory::{RunDirectory, run_id, write_status};
pub use profile::{Profile, MAX_SECONDS, MAX_PRODUCT_SECONDS};
pub use report::Report;

#[derive(Debug)]
pub struct AudioSummary { pub frames: u64, pub nonzero_frames: u64 }

pub type HostResult<T> = splitcast_zero_reactive::Result<T>;
pub fn host_error(e: impl std::fmt::Display) -> splitcast_zero_reactive::Error {
    splitcast_zero_reactive::Error::new(e.to_string())
}
pub fn host<T>(r: anyhow::Result<T>) -> HostResult<T> { r.map_err(host_error) }
