//! Per-Wayland-connection release queue. All wl-proxy objects stay on their owner thread.
use std::{cell::RefCell, os::fd::{AsRawFd, FromRawFd, OwnedFd}, rc::Rc};
use wl_proxy::protocols::wayland::wl_buffer::WlBuffer;
unsafe extern "C" { fn zc_broker_release_ready(slot: i32) -> i32; }
struct Queue { wake: OwnedFd, pending: Vec<(Rc<WlBuffer>, i32)> }
thread_local! { static QUEUE: RefCell<Option<Queue>> = const { RefCell::new(None) }; }
pub fn init() -> std::io::Result<()> {
    let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
    if fd < 0 { return Err(std::io::Error::last_os_error()); }
    QUEUE.with(|q| *q.borrow_mut() = Some(Queue { wake: unsafe { OwnedFd::from_raw_fd(fd) }, pending: Vec::new() }));
    Ok(())
}
pub fn fd() -> i32 { QUEUE.with(|q| q.borrow().as_ref().expect("release queue").wake.as_raw_fd()) }
pub fn push(buffer: Rc<WlBuffer>, slot: i32) {
    QUEUE.with(|q| q.borrow_mut().as_mut().expect("release queue").pending.push((buffer, slot)));
}
pub fn cancel(buffer: &Rc<WlBuffer>) {
    QUEUE.with(|q| q.borrow_mut().as_mut().expect("release queue").pending.retain(|(b, _)| !Rc::ptr_eq(b, buffer)));
}
pub fn drain() -> std::io::Result<()> {
    let mut count = 0u64;
    let r = unsafe { libc::read(fd(), (&mut count as *mut u64).cast(), 8) };
    if r != 8 {
        if r < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::WouldBlock { return Ok(()); }
        return Err(std::io::Error::last_os_error());
    }
    QUEUE.with(|q| {
        q.borrow_mut().as_mut().expect("release queue").pending.retain(|(buffer, slot)| {
            if unsafe { zc_broker_release_ready(*slot) } == 0 { return true; }
            if let Err(e) = buffer.try_send_release() { eprintln!("FATAL deferred release send: {e:?}"); std::process::exit(1); }
            false
        });
    });
    Ok(())
}
