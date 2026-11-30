//! One-shot native VPP experiment. Requires an isolated, explicitly armed
//! R10 game. No pixels are mapped, no frames are encoded or transmitted.
//! A post-R failure intentionally closes the lease without claiming completion.
use splitcast_zero_encoding::{Epoch, Frame, now_ns};
use std::{
    ffi::{c_void, c_int}, fs::OpenOptions, io::{self, ErrorKind},
    os::fd::{AsRawFd, AsFd, FromRawFd, OwnedFd},
    path::PathBuf,
};

unsafe extern "C" {
    fn vaGetDisplayDRM(fd: c_int) -> *mut c_void;
    fn vaInitialize(d: *mut c_void, major: *mut c_int, minor: *mut c_int) -> c_int;
    fn vaTerminate(d: *mut c_void) -> c_int;
    fn vaDestroyConfig(d: *mut c_void, config: u32) -> c_int;
    fn vaDestroyContext(d: *mut c_void, context: u32) -> c_int;
    fn vaDestroySurfaces(d: *mut c_void, ids: *mut u32, count: c_int) -> c_int;
    fn vaDestroyBuffer(d: *mut c_void, id: u32) -> c_int;
    fn vaSyncSurface(d: *mut c_void, id: u32) -> c_int;
    fn zc_va_vpp_config(d: *mut c_void,w:u32,h:u32,c:*mut u32,v:*mut u32)->c_int;
    fn zc_va_nv12(d: *mut c_void,w:u32,h:u32,id:*mut u32,fd:*mut c_int)->c_int;
    fn zc_va_import_rgb(d: *mut c_void,f:*const Frame,fd:c_int,id:*mut u32)->c_int;
    fn zc_va_submit_vpp(d: *mut c_void,v:u32,rgb:u32,dst:u32,w:u16,h:u16,b:*mut u32)->c_int;
    fn zc_va_writer_fence(fd:c_int)->c_int;
    fn zc_va_fence_status(fd:c_int)->c_int;
}
fn check(stage:&str, status:c_int)->io::Result<()> {
    if status==0 { Ok(()) } else { Err(io::Error::other(format!("{stage}: VA status {status}"))) }
}
fn fence(fd:c_int)->io::Result<OwnedFd> {
    let raw=unsafe { zc_va_writer_fence(fd) };
    if raw<0 { Err(io::Error::last_os_error()) } else { Ok(unsafe { OwnedFd::from_raw_fd(raw) }) }
}
fn status(fd:&OwnedFd)->c_int { unsafe { zc_va_fence_status(fd.as_raw_fd()) } }

fn main()->io::Result<()> {
    let args:Vec<_>=std::env::args_os().collect();
    if args.len()!=3 || args[1]!="--isolated-game" {
        return Err(io::Error::new(ErrorKind::InvalidInput,
            "usage: vpp-probe --isolated-game /dev/dri/renderD128; close OBS first; a post-R fault may stop the capture/game process"));
    }
    let drm=OpenOptions::new().read(true).write(true).open(&args[2])?;
    let d=unsafe { vaGetDisplayDRM(drm.as_raw_fd()) };
    if d.is_null() { return Err(io::Error::other("vaGetDisplayDRM")); }
    let mut major=0;let mut minor=0;
    check("vaInitialize",unsafe { vaInitialize(d,&mut major,&mut minor) })?;
    let result=probe(d);
    // On a post-submit fault the R10 connection has already failed closed.
    // This is a disposable process; never resume after uncertain GPU work.
    if result.is_ok() { check("vaTerminate",unsafe { vaTerminate(d) })?; }
    result
}

fn probe(d:*mut c_void)->io::Result<()> {
    // QSV frame_info aligns coded dimensions to 16; visible region stays 1366x768.
    let (w,h)=(1376,768);
    let(mut config,mut context,mut dst,mut dst_fd)=(u32::MAX,u32::MAX,u32::MAX,-1);
    check("VPP context",unsafe { zc_va_vpp_config(d,w,h,&mut config,&mut context) })?;
    check("NV12 allocation/export",unsafe { zc_va_nv12(d,w,h,&mut dst,&mut dst_fd) })?;
    if dst_fd<0 {return Err(io::Error::other("missing destination DMA-BUF"));}
    let output=unsafe { OwnedFd::from_raw_fd(dst_fd) };
    // Preflight before touching the game: dedicated destination, no old writers.
    let before=fence(output.as_raw_fd())?;
    if status(&before)!=1 {return Err(io::Error::other("destination not idle"));}
    drop(before);
    let runtime=std::env::var_os("XDG_RUNTIME_DIR").ok_or_else(||
        io::Error::new(ErrorKind::NotFound,"XDG_RUNTIME_DIR"))?;
    let epoch=Epoch::open(PathBuf::from(runtime).join("splitcast-zero-obs"))?;
    let result=if let Some(offer)=epoch.acquire(None,now_ns()+6_000_000)? {
        let frame=*offer.frame();
        let reading=offer.begin()?;
        let input=reading.dma_buf()?;
        let start=now_ns();
        let(mut rgb,mut buffer)=(u32::MAX,u32::MAX);
        check("RGB original allocation import/re-export",
            unsafe { zc_va_import_rgb(d,&frame,input.as_raw_fd(),&mut rgb) })?;
        check("VPP submit",unsafe { zc_va_submit_vpp(d,context,rgb,dst,
            frame.width as u16,frame.height as u16,&mut buffer) })?;
        // The destination is exclusive and was idle. Observe a new, pending
        // writer dependency before waiting. Never synthesize a fence when
        // an implicit-sync driver does not expose a usable dependency.
        let completion=fence(output.as_raw_fd())?;
        let pending=status(&completion);
        check("VPP destination completion",unsafe { vaSyncSurface(d,dst) })?;
        let finished=status(&completion);
        check("destroy VPP parameters",unsafe { vaDestroyBuffer(d,buffer) })?;
        check("destroy RGB import",unsafe { vaDestroySurfaces(d,&mut rgb,1) })?;
        if pending!=0 || finished!=1 {
            return Err(io::Error::other(format!("inconclusive GPU writer fence {pending}->{finished}; fail closed")));
        }
        // SAFETY: exclusive destination writer was pending immediately after
        // VPP submission, then signaled after actual VA completion. The VPP
        // operation and its source import are finished; no future RGB reads.
        unsafe { reading.finish(completion.as_fd())?; }
        println!("VPP_PROBE session={} generation={} visible={}x{} coded={}x{} writer_fence={}->{} elapsed_ns={} epoch_current={}",
            frame.session,frame.generation,frame.width,frame.height,w,h,pending,finished,now_ns()-start,epoch.is_current());
        Ok(())
    } else {
        Err(io::Error::new(ErrorKind::WouldBlock,"no R10 grant; no GPU read"))
    };
    check("destroy NV12",unsafe { vaDestroySurfaces(d,&mut dst,1) })?;
    check("destroy VPP context",unsafe { vaDestroyContext(d,context) })?;
    check("destroy VPP config",unsafe { vaDestroyConfig(d,config) })?;
    result
}
