//! Isolated one-shot VPP diagnostic; optional direct VAAPI encode, no publication.
use splitcast_zero_capture_lease::{Epoch, now_ns};
use splitcast_zero_encoding::vaapi::{CODED, Nv12, Vpp};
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
    let encode = args.get(3).is_some_and(|arg| arg == "--encode");
    if (args.len() != 3 && !(args.len() == 4 && encode)) || args[1] != "--isolated-game" {
        return Err(io::Error::new(ErrorKind::InvalidInput,
            "usage: vpp-probe --isolated-game /dev/dri/renderD128 [--encode]; close OBS first; a post-R fault can quarantine an original BO; gameplay survival is not yet physically accepted"));
    }
    if encode && !cfg!(feature = "ffmpeg-probe") {
        return Err(io::Error::new(ErrorKind::Unsupported, "build with --features ffmpeg-probe"));
    }
    let drm = OpenOptions::new().read(true).write(true).open(&args[2])?;
    let d = unsafe { vaGetDisplayDRM(drm.as_raw_fd()) };
    if d.is_null() { return Err(io::Error::other("vaGetDisplayDRM")); }
    let (mut major, mut minor) = (0, 0);
    check("vaInitialize", unsafe { vaInitialize(d, &mut major, &mut minor) })?;
    let result = probe(d, encode);
    // On a post-R error the broker quarantines; terminate this consumer.
    if result.is_ok() { check("vaTerminate", unsafe { vaTerminate(d) })?; }
    result
}
fn probe(d: *mut c_void, encode: bool) -> io::Result<()> {
    #[cfg(not(feature = "ffmpeg-probe"))]
    let _ = encode;
    #[cfg(feature = "ffmpeg-probe")]
    let encoder = if encode { Some(AvEncoder::open(d)?) } else { None };
    let mut vpp = unsafe { Vpp::new(d)? };
    let output = unsafe { Nv12::allocate(d)? };
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .ok_or_else(|| io::Error::new(ErrorKind::NotFound, "XDG_RUNTIME_DIR"))?;
    let epoch = Epoch::open(PathBuf::from(runtime).join("splitcast-zero-obs"))?;
    let Some(offer) = epoch.acquire_synchronized(None, now_ns() + 6_000_000)? else {
        unsafe { output.destroy(d)?; }
        return Err(io::Error::new(ErrorKind::WouldBlock, "no R10 grant; no GPU read"));
    };
    let e = unsafe { vpp.convert(offer, &output)? };
    println!("VPP_PROBE session={} generation={} visible={}x{} coded={}x{} completion=vaapi_synchronized elapsed_ns={} epoch_current={}",
        e.frame.session, e.frame.generation, e.frame.width, e.frame.height,
        CODED.0, CODED.1, e.elapsed_ns, e.epoch_current && epoch.is_current());
    #[cfg(feature = "ffmpeg-probe")]
    if let Some(enc) = encoder {
        if !e.epoch_current || !epoch.is_current() {
            return Err(io::Error::other("source revoked before encode"));
        }
        let (bytes, packets, keys) = enc.encode(output.id())?;
        check("sync NV12 after encoder drain", unsafe { vaSyncSurface(d, output.id()) })?;
        if !epoch.is_current() { return Err(io::Error::other("source revoked during encode")); }
        println!("VAAPI_ENCODE_PROBE bytes={bytes} packets={packets} key_packets={keys} direct_surface={}", output.id());
    }
    unsafe { output.destroy(d)?; }
    Ok(())
}

#[cfg(feature = "ffmpeg-probe")]
unsafe extern "C" {
    fn zc_av_open(d: *mut c_void, w: c_int, h: c_int, cw: c_int, ch: c_int,
        out: *mut *mut c_void) -> c_int;
    fn zc_av_encode_once(e: *mut c_void, id: u32, bytes: *mut u64,
        packets: *mut u32, keys: *mut u32) -> c_int;
    fn zc_av_close(e: *mut c_void);
    fn vaSyncSurface(d: *mut c_void, id: u32) -> c_int;
}
#[cfg(feature = "ffmpeg-probe")]
struct AvEncoder(*mut c_void);
#[cfg(feature = "ffmpeg-probe")]
impl AvEncoder {
    fn open(d: *mut c_void) -> io::Result<Self> {
        use splitcast_zero_encoding::vaapi::VISIBLE;
        let mut enc = std::ptr::null_mut();
        let r = unsafe { zc_av_open(d, VISIBLE.0 as c_int, VISIBLE.1 as c_int,
            CODED.0 as c_int, CODED.1 as c_int, &mut enc) };
        if r < 0 || enc.is_null() { return Err(io::Error::other(format!("h264_vaapi open: {r}"))); }
        println!("VAAPI_ENCODER_OPENED; no R10 read yet");
        Ok(Self(enc))
    }
    fn encode(self, id: u32) -> io::Result<(u64, u32, u32)> {
        let (mut bytes, mut packets, mut keys) = (0, 0, 0);
        let r = unsafe { zc_av_encode_once(self.0, id, &mut bytes, &mut packets, &mut keys) };
        drop(self);
        if r < 0 { Err(io::Error::other(format!("h264_vaapi encode/drain: {r}"))) }
        else { Ok((bytes, packets, keys)) }
    }
}
#[cfg(feature = "ffmpeg-probe")]
impl Drop for AvEncoder {
    fn drop(&mut self) { unsafe { zc_av_close(self.0); } }
}
