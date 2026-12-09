//! Host implementations are grouped by physical responsibility.
//! There is no scenario-specific reconciler or resource registry.
use splitcast_zero_reactive::Error;
pub(super) type HostResult<T> = splitcast_zero_reactive::Result<T>;
pub(super) fn host_error(e: impl std::fmt::Display) -> Error { Error::new(e.to_string()) }
pub(super) fn host<T>(r: anyhow::Result<T>) -> HostResult<T> { r.map_err(host_error) }

pub(super) mod audio;
pub(super) mod capture;
pub(super) mod evidence;
pub(super) mod recording;
pub(super) mod sender;
pub(super) mod stream;
pub(super) mod transport;
pub(super) mod video;
