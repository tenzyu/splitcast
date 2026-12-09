//! Native encoding and color conversion. Capture lease ownership lives in
//! splitcast-zero-capture-lease.
#![cfg(target_os = "linux")]
#[cfg(feature = "vaapi")]
pub mod vaapi;

#[cfg(feature = "vaapi")]
pub mod pool;
