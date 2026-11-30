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
    if args.len() != 3 { eprintln!("usage: zc-obs-proxy private-socket arm-file"); exit(2); }
    let path = CString::new(args[1].as_str()).expect("socket path");
    let fd = unsafe { zc_listen(path.as_ptr()) };
    if fd < 0 { eprintln!("BLOCKED: listener: {}", std::io::Error::last_os_error()); exit(2); }
    let shared = Shared::new(unsafe { OwnedFd::from_raw_fd(fd) }, PathBuf::from(&args[2]));
    let acceptor = Acceptor::new(1000, false).expect("proxy setup");
    let mut game = Command::new("osu-lazer");
    game.with_wayland_display(acceptor.display()).env_remove("WAYLAND_SOCKET");
    if let Some(root) = std::env::var_os("ZC_MESA_RESERVE") {
        let root = std::fs::canonicalize(root).expect("Mesa reserve path");
        let manifest = root.join("share/glvnd/egl_vendor.d/50_mesa.json");
        if !root.starts_with("/nix/store") || !root.join("share/zc-mesa-reserve").is_file()
            || !manifest.is_file() || !root.join("lib/dri/iris_dri.so").is_file() {
            eprintln!("BLOCKED invalid isolated Mesa reserve"); exit(2);
        }
        game.env("__EGL_VENDOR_LIBRARY_FILENAMES", manifest)
            .env("LIBGL_DRIVERS_PATH", root.join("lib/dri"));
        eprintln!("ZC_MESA_RESERVE {}", root.display());
    } else if std::env::var("ZC_ALLOW_STOCK_POOL").as_deref() != Ok("1") {
        eprintln!("BLOCKED choose isolated Mesa reserve or explicitly allow stock-pool diagnostic"); exit(2);
    }
    let mut child = game.spawn().expect("launch osu-lazer");
    eprintln!("ZC_GAME_PID {}", child.id());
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
    proxy::run(acceptor, shared);
}
