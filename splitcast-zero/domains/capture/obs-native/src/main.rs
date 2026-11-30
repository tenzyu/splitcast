//! Splitcast Zero native capture PoC entrypoint. No encoder.
mod authority;
mod wayland;
use std::{ffi::{CString, c_char}, os::fd::{FromRawFd, OwnedFd}, path::PathBuf, process::{Command, exit}, thread, time::{Duration, Instant}};
use wl_proxy::{baseline::Baseline, simple::{SimpleProxy, SimpleCommandExt}};
use authority::Shared;
unsafe extern "C" { fn zc_listen(path: *const c_char) -> i32; }
fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 3 { eprintln!("usage: zc-obs-proxy private-socket arm-file"); exit(2); }
    let path = CString::new(args[1].as_str()).expect("socket path");
    let fd = unsafe { zc_listen(path.as_ptr()) };
    if fd < 0 { eprintln!("BLOCKED: listener: {}", std::io::Error::last_os_error()); exit(2); }
    let shared = Shared::new(unsafe { OwnedFd::from_raw_fd(fd) }, PathBuf::from(&args[2]));
    let proxy = SimpleProxy::new(Baseline::ALL_OF_THEM).expect("proxy setup");
    let mut child = Command::new("osu-lazer").with_wayland_display(proxy.display())
        .env_remove("WAYLAND_SOCKET").spawn().expect("launch osu-lazer");
    let monitor = shared.clone();
    thread::spawn(move || {
        let status = child.wait().expect("wait for osu-lazer");
        monitor.disarm();
        let deadline = Instant::now() + Duration::from_secs(5);
        while authority::active() && Instant::now() < deadline { thread::sleep(Duration::from_millis(10)); }
        authority::summary();
        let active = authority::active();
        eprintln!("ZC_EXIT active={active} child={status}");
        exit(if status.success() && !active { 0 } else { 3 });
    });
    let err = proxy.run(move || shared.clone());
    eprintln!("BLOCKED: proxy terminated: {err}");
    exit(2);
}
