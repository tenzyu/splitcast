//! Isolated one-shot VPP diagnostic. No GPU output is published or encoded.
use splitcast_zero_encoding::{Epoch, now_ns, vaapi::{CODED, Nv12, Vpp}};
use std::{ffi::{c_int, c_void}, fs::OpenOptions, io::{self, ErrorKind},
    os::fd::AsRawFd, path::PathBuf};

unsafe extern "C" {
    fn vaGetDisplayDRM(fd: c_int) -> *mut c_void;
    fn vaInitialize(d: *mut c_void, major: *mut c_int, minor: *mut c_int) -> c_int;
    fn vaTerminate(d: *mut c_void) -> c_int;
}
fn check(stage: &str, status: c_int) -> io::Result<()> {
    if status == 0 { Ok(()) } else { Err(io::Error::other(format!("{stage}: VA status {status}"))) }
}
fn main() -> io::Result<()> {
    let args: Vec<_> = std::env::args_os().collect();
    if args.len() != 3 || args[1] != "--isolated-game" {
        return Err(io::Error::new(ErrorKind::InvalidInput,
            "usage: vpp-probe --isolated-game /dev/dri/renderD128; close OBS first; a post-R fault may stop the capture/game process"));
    }
    let drm = OpenOptions::new().read(true).write(true).open(&args[2])?;
    let d = unsafe { vaGetDisplayDRM(drm.as_raw_fd()) };
    if d.is_null() { return Err(io::Error::other("vaGetDisplayDRM")); }
    let (mut major, mut minor) = (0, 0);
    check("vaInitialize", unsafe { vaInitialize(d, &mut major, &mut minor) })?;
    let result = probe(d);
    // On a post-R error the R10 broker fails closed; terminate this process.
    if result.is_ok() { check("vaTerminate", unsafe { vaTerminate(d) })?; }
    result
}
fn probe(d: *mut c_void) -> io::Result<()> {
    let mut vpp = unsafe { Vpp::new(d)? };
    let output = unsafe { Nv12::allocate(d)? };
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .ok_or_else(|| io::Error::new(ErrorKind::NotFound, "XDG_RUNTIME_DIR"))?;
    let epoch = Epoch::open(PathBuf::from(runtime).join("splitcast-zero-obs"))?;
    let Some(offer) = epoch.acquire(None, now_ns() + 6_000_000)? else {
        unsafe { output.destroy(d)?; }
        return Err(io::Error::new(ErrorKind::WouldBlock, "no R10 grant; no GPU read"));
    };
    let e = unsafe { vpp.convert(offer, &output)? };
    unsafe { output.destroy(d)?; }
    println!("VPP_PROBE session={} generation={} visible={}x{} coded={}x{} writer_fence=0->1 elapsed_ns={} epoch_current={}",
        e.frame.session, e.frame.generation, e.frame.width, e.frame.height,
        CODED.0, CODED.1, e.elapsed_ns, e.epoch_current && epoch.is_current());
    Ok(())
}
