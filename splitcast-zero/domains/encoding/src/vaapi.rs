//! Experimental VAAPI conversion boundary. No scheduling, encoder or transport.
//! Both the isolated diagnostic and the pinned flestr adapter use this code.
use crate::{Frame, Offered, now_ns};
use std::{ffi::{c_int, c_void}, io, os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd}};

unsafe extern "C" {
    fn vaDestroyConfig(d: *mut c_void, config: u32) -> c_int;
    fn vaDestroyContext(d: *mut c_void, context: u32) -> c_int;
    fn vaDestroySurfaces(d: *mut c_void, ids: *mut u32, count: c_int) -> c_int;
    fn vaDestroyBuffer(d: *mut c_void, id: u32) -> c_int;
    fn vaSyncSurface(d: *mut c_void, id: u32) -> c_int;
    fn zc_va_vpp_config(d: *mut c_void, w: u32, h: u32, c: *mut u32, v: *mut u32) -> c_int;
    fn zc_va_nv12(d: *mut c_void, w: u32, h: u32, id: *mut u32, fd: *mut c_int, bytes: *mut u32) -> c_int;
    fn zc_va_import_rgb(d: *mut c_void, f: *const Frame, fd: c_int, id: *mut u32) -> c_int;
    fn zc_va_submit_vpp(d: *mut c_void, v: u32, rgb: u32, dst: u32, w: u16, h: u16, b: *mut u32) -> c_int;
    fn zc_va_writer_fence(fd: c_int) -> c_int;
    fn zc_va_fence_status(fd: c_int) -> c_int;
    fn zc_va_describe_fence(fd: c_int, stage: *const std::ffi::c_char);
    fn zc_va_fast_completion(fd: c_int, submitted_ns: u64, observed_ns: u64) -> c_int;
}

pub const VISIBLE: (u32, u32) = (1366, 768);
pub const CODED: (u32, u32) = (1376, 768);

fn check(stage: &str, status: c_int) -> io::Result<()> {
    if status == 0 { Ok(()) } else { Err(io::Error::other(format!("{stage}: VA status {status}"))) }
}
fn fence(fd: &OwnedFd) -> io::Result<OwnedFd> {
    let raw = unsafe { zc_va_writer_fence(fd.as_raw_fd()) };
    if raw < 0 { Err(io::Error::last_os_error()) } else { Ok(unsafe { OwnedFd::from_raw_fd(raw) }) }
}
fn status(fd: &OwnedFd) -> c_int { unsafe { zc_va_fence_status(fd.as_raw_fd()) } }

/// Unmapped native allocation. Its owner must keep the originating VA display
/// alive and explicitly destroy the surface after every native reader releases.
pub struct Nv12 {
    id: u32,
    fd: OwnedFd,
    bytes: u32,
}
impl Nv12 {
    pub fn id(&self) -> u32 { self.id }
    pub fn allocation_bytes(&self) -> usize { self.bytes as usize }

    /// # Safety
    /// display is a live initialized VA display and remains live through destroy.
    pub unsafe fn allocate(display: *mut c_void) -> io::Result<Self> {
        let (mut id, mut fd, mut bytes) = (u32::MAX, -1, 0);
        check("NV12 allocation/export", unsafe { zc_va_nv12(display, CODED.0, CODED.1, &mut id, &mut fd, &mut bytes) })?;
        if fd < 0 { return Err(io::Error::other("missing NV12 DMA-BUF")); }
        Ok(Self { id, fd: unsafe { OwnedFd::from_raw_fd(fd) }, bytes })
    }

    /// # Safety
    /// Use the original live VA display; all GPU operations and readers must
    /// have completed. Call once, even when the source epoch has changed.
    pub unsafe fn destroy(mut self, display: *mut c_void) -> io::Result<()> {
        check("destroy NV12", unsafe { vaDestroySurfaces(display, &mut self.id, 1) })
    }
}

#[derive(Debug)]
pub struct Evidence {
    pub frame: Frame,
    pub elapsed_ns: u64,
    pub epoch_current: bool,
}

/// Consumer-owned VPP context. It is not shared with the sender worker.
/// The raw display is borrowed from the caller, not initialized here.
pub struct Vpp {
    display: *mut c_void,
    config: u32,
    context: u32,
    poisoned: bool,
    fast_completions: u64,
}

impl Vpp {
    /// # Safety
    /// The initialized VA display must remain live through Drop.
    pub unsafe fn new(display: *mut c_void) -> io::Result<Self> {
        let (mut config, mut context) = (u32::MAX, u32::MAX);
        check("VPP context", unsafe { zc_va_vpp_config(display, CODED.0, CODED.1, &mut config, &mut context) })?;
        Ok(Self { display, config, context, poisoned: false, fast_completions: 0 })
    }

    /// # Safety
    /// The destination is on this display, exclusively writable, and not
    /// referenced by any native encoder reader. This call may block on the
    /// consumer thread; never call it in the producer or transport worker.
    /// A post-R failure poisons this context and requires isolated-session
    /// termination. Never retry uncertain work or send fabricated completion.
    pub unsafe fn convert(&mut self, offer: Offered, output: &Nv12) -> io::Result<Evidence> {
        if self.poisoned { return Err(io::Error::other("VPP context poisoned")); }
        let frame = *offer.frame();
        if (frame.width, frame.height) != VISIBLE {
            return Err(io::Error::other("unexpected R10 visible layout"));
        }
        // A pool slot is selected before acquiring the offer. No stale writer
        // dependency may be mistaken for completion of the following submit.
        let prior = fence(&output.fd)?;
        if status(&prior) != 1 {
            return Err(io::Error::other("destination not idle"));
        }
        let reading = offer.begin()?;
        self.poisoned = true;
        let input = reading.dma_buf()?;
        let start = now_ns();
        let (mut rgb, mut buffer) = (u32::MAX, u32::MAX);
        check("RGB original allocation import/re-export",
            unsafe { zc_va_import_rgb(self.display, &frame, input.as_raw_fd(), &mut rgb) })?;
        let submitted_at = now_ns();
        check("VPP submit", unsafe { zc_va_submit_vpp(self.display, self.context, rgb, output.id,
            frame.width as u16, frame.height as u16, &mut buffer) })?;
        let completion = fence(&output.fd)?;
        let pending = status(&completion);
        let observed_at = now_ns();
        check("VPP destination completion", unsafe { vaSyncSurface(self.display, output.id) })?;
        let finished = status(&completion);
        check("destroy VPP parameters", unsafe { vaDestroyBuffer(self.display, buffer) })?;
        check("destroy RGB import", unsafe { vaDestroySurfaces(self.display, &mut rgb, 1) })?;
        let fast = pending == 1 && finished == 1
            && unsafe { zc_va_fast_completion(completion.as_raw_fd(), submitted_at, observed_at) } == 1;
        if finished != 1 || (pending != 0 && !fast) {
            eprintln!("VPP_FENCE submit_ns={submitted_at} observe_ns={observed_at} pending={pending} finished={finished}");
            unsafe {
                zc_va_describe_fence(prior.as_raw_fd(), c"prior".as_ptr());
                zc_va_describe_fence(completion.as_raw_fd(), c"completion".as_ptr());
            }
            return Err(io::Error::other(format!("inconclusive GPU writer fence {pending}->{finished}; fail closed")));
        }
        drop(prior);
        let epoch_current = reading.is_current();
        // Exclusive output had no prior writer. The post-submit snapshot
        // represents a real writer, completed before releasing the RGB lease.
        unsafe { reading.finish(completion.as_fd())?; }
        self.fast_completions += u64::from(fast);
        self.poisoned = false;
        Ok(Evidence { frame, elapsed_ns: now_ns() - start, epoch_current })
    }
    pub fn fast_completions(&self) -> u64 { self.fast_completions }

    pub fn poisoned(&self) -> bool { self.poisoned }
}

impl Drop for Vpp {
    fn drop(&mut self) {
        // Do not pretend an uncertain context is reusable. The enclosing
        // isolated process must terminate; VA display teardown is then final.
        if !self.poisoned {
            unsafe {
                let _ = vaDestroyContext(self.display, self.context);
                let _ = vaDestroyConfig(self.display, self.config);
            }
        }
    }
}

#[cfg(test)]
mod fast_fence_tests {
    use std::{ffi::{c_char, CStr}, os::fd::AsRawFd};
    unsafe extern "C" {
        fn zc_va_fast_fence_entry(status: i32, signal_ns: u64, driver: *const c_char,
            timeline: *const c_char, submitted_ns: u64, observed_ns: u64) -> i32;
    }
    fn valid(status: i32, signal: u64, driver: &CStr, timeline: &CStr) -> bool {
        unsafe { zc_va_fast_fence_entry(status, signal, driver.as_ptr(), timeline.as_ptr(), 100, 200) == 1 }
    }
    #[test]
    fn invalid_descriptor_cannot_authorize_fast_completion() {
        let file = std::fs::File::open("/dev/null").unwrap();
        assert_eq!(unsafe { super::zc_va_fast_completion(file.as_raw_fd(), 100, 200) }, 0);
    }
    #[test]
    fn fast_fence_rejects_stub_stale_error_and_out_of_window() {
        assert!(valid(1, 150, c"0000:00:02.0", c"vpp"));
        assert!(valid(1, 100, c"0000:00:02.0", c"vpp"));
        assert!(valid(1, 200, c"0000:00:02.0", c"vpp"));
        for (status, signal, driver, timeline) in [
            (1, 150, c"stub", c"stub"),
            (1, 150, c"stub", c"vpp"),
            (1, 150, c"0000:00:02.0", c"stub"),
            (1, 150, c"", c"vpp"),
            (1, 150, c"0000:00:02.0", c""),
            (1, 99, c"0000:00:02.0", c"vpp"),
            (1, 201, c"0000:00:02.0", c"vpp"),
            (1, 0, c"0000:00:02.0", c"vpp"),
            (0, 150, c"0000:00:02.0", c"vpp"),
            (-5, 150, c"0000:00:02.0", c"vpp"),
        ] {
            assert!(!valid(status, signal, driver, timeline));
        }
    }
}
