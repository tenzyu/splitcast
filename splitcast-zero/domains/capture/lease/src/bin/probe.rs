//! Explicit one-shot metadata-only probe. No GPU reads, no pixel output.
use std::{io, path::PathBuf};
use splitcast_zero_capture_lease::{Epoch, now_ns};

fn main() -> io::Result<()> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "XDG_RUNTIME_DIR"))?;
    let epoch = Epoch::open(PathBuf::from(runtime).join("splitcast-zero-obs"))?;
    match epoch.acquire(None, now_ns() + 1_000_000)? {
        Some(offer) => {
            println!("offer={:?}; cancelling without GPU read", offer.frame());
            drop(offer);
        }
        None => {
            println!("no offer within demand window; no GPU read");
        }
    }
    Ok(())
}
