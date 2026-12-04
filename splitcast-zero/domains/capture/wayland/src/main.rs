//! Splitcast Zero native capture PoC entrypoint. No encoder.
mod authority;
mod deferred;
mod proxy;
mod wayland;
use std::{ffi::{CString, c_char}, os::fd::{FromRawFd, OwnedFd}, path::PathBuf, process::{Command, exit}, thread, time::{Duration, Instant}};
use wl_proxy::{acceptor::Acceptor, simple::SimpleCommandExt};
use authority::Shared;
unsafe extern "C" { fn zc_listen(path: *const c_char) -> i32; }
fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 5 || args[3].is_empty() { eprintln!("usage: zc-obs-proxy private-socket arm-file app-id producer [args...]"); exit(2); }
    let path = CString::new(args[1].as_str()).expect("socket path");
    let fd = unsafe { zc_listen(path.as_ptr()) };
    if fd < 0 { eprintln!("BLOCKED: listener: {}", std::io::Error::last_os_error()); exit(2); }
    let shared = Shared::new(unsafe { OwnedFd::from_raw_fd(fd) }, PathBuf::from(&args[2]), args[3].clone());
    let acceptor = Acceptor::new(1000, false).expect("proxy setup");
    let mut game = Command::new(&args[4]);
    game.args(&args[5..]).with_wayland_display(acceptor.display()).env_remove("WAYLAND_SOCKET");
    let mut child = game.spawn().expect("launch producer");
    eprintln!("ZC_GAME_PID {}", child.id());
    let monitor = shared.clone();
    thread::spawn(move || {
        let status = child.wait().expect("wait for producer");
        monitor.disarm();
        let deadline = Instant::now() + Duration::from_secs(5);
        while authority::active() && Instant::now() < deadline { thread::sleep(Duration::from_millis(10)); }
        authority::summary();
        let active = authority::active();
        eprintln!("ZC_EXIT active={active} child={status}");
        exit(if status.success() && !active { 0 } else { 3 });
    });
    proxy::run(acceptor, shared);
}
