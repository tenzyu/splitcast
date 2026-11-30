//! Use the existing wl-proxy State poll API so GPU completion never runs on dispatch.
use std::{os::fd::{AsRawFd, OwnedFd}, rc::Rc, thread};
use wl_proxy::{acceptor::Acceptor, baseline::Baseline, client::ClientHandler, state::{Destructor, State}};
use crate::{authority::Shared, deferred};
struct Disconnect { _destructor: Destructor }
impl ClientHandler for Disconnect { fn disconnected(self: Box<Self>) {} }
fn connection(socket: OwnedFd, shared: Shared) -> Result<(), Box<dyn std::error::Error>> {
    deferred::init()?;
    let state = State::builder(Baseline::ALL_OF_THEM).build()?;
    let _guard = state.create_destructor();
    let client = state.add_client(&Rc::new(socket))?;
    client.set_handler(Disconnect { _destructor: state.create_destructor() });
    client.display().set_handler(shared);
    while state.is_not_destroyed() {
        state.before_poll()?;
        let mut fds = [
            libc::pollfd { fd: state.poll_fd().as_raw_fd(), events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: deferred::fd(), events: libc::POLLIN, revents: 0 },
        ];
        let r = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1) };
        if r < 0 {
            let e = std::io::Error::last_os_error();
            if e.kind() == std::io::ErrorKind::Interrupted { continue; }
            return Err(e.into());
        }
        if fds[0].revents != 0 { state.dispatch_available()?; }
        if !state.is_not_destroyed() { break; }
        if fds[1].revents & libc::POLLIN != 0 { deferred::drain()?; }
        if fds[1].revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
            return Err(std::io::Error::other("deferred release eventfd failed").into());
        }
    }
    Ok(())
}
pub fn run(acceptor: Rc<Acceptor>, shared: Shared) -> ! {
    loop {
        let socket = acceptor.accept().expect("proxy accept").expect("blocking accept");
        let shared = shared.clone();
        thread::spawn(move || {
            if let Err(e) = connection(socket, shared.clone()) {
                shared.disarm();
                eprintln!("BLOCKED: proxy connection: {e}");
            }
        });
    }
}
