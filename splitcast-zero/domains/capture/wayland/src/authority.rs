//! Capture ownership authority and source-selection policy, independent of OBS.
use std::{collections::{HashMap, HashSet}, ffi::{CString, c_char}, os::fd::{AsRawFd, OwnedFd},
    path::PathBuf, process::exit, sync::{Arc, Mutex, atomic::{AtomicU64, Ordering}}};

unsafe extern "C" {
    fn zc_broker_start(listener: i32, arm_path: *const c_char) -> i32;
    fn zc_broker_register(fd: i32, stride: u32, offset: u32, modifier: u64, device: u64, inode: u64, wake: i32) -> i32;
    fn zc_broker_publish(slot: i32, generation: u64, commit_ns: u64) -> i32;
    fn zc_broker_retire(slot: i32) -> i32;
    fn zc_broker_unregister(slot: i32) -> i32;
    fn zc_broker_alias(device: u64, inode: u64) -> i32;
    fn zc_broker_forget_live();
    fn zc_broker_disable() -> i32;
    fn zc_broker_active() -> i32;
    fn zc_broker_summary();
    fn zc_now_ns() -> u64;
}

pub type Key = (u64, u64);

#[derive(Default)]
struct Selection {
    selected: Option<u64>,
    eligible: HashSet<u64>,
    seen: HashMap<Key, bool>,
    stopped: bool,
}

/// Pure publication intent; creating SOURCE and publishing are native commits.
#[derive(Debug, PartialEq, Eq)]
enum Publication { Reject, Existing, Bind }
impl Selection {
    fn publication(&self, token: u64) -> Publication {
        if self.stopped || self.eligible.len() != 1 || !self.eligible.contains(&token) {
            return Publication::Reject;
        }
        match self.selected {
            Some(selected) if selected == token => Publication::Existing,
            Some(_) => Publication::Reject,
            None => Publication::Bind,
        }
    }
}

struct Inner {
    _listener: OwnedFd,
    armed: PathBuf,
    app: String,
    seq: AtomicU64,
    state: Mutex<Selection>,
}

#[derive(Clone)]
pub struct Shared(Arc<Inner>);

impl Shared {
    pub fn new(listener: OwnedFd, armed: PathBuf, app: String) -> Self {
        let path = CString::new(armed.as_os_str().as_encoded_bytes()).expect("arm path");
        if unsafe { zc_broker_start(listener.as_raw_fd(), path.as_ptr()) } != 0 {
            eprintln!("BLOCKED: lease broker startup");
            exit(2);
        }
        Self(Arc::new(Inner { _listener: listener, armed, app, seq: AtomicU64::new(1), state: Mutex::new(Selection::default()) }))
    }
    pub fn app(&self) -> &str { &self.0.app }
    pub fn next(&self) -> u64 { self.0.seq.fetch_add(1, Ordering::Relaxed) }
    fn stop_locked(&self, state: &mut Selection, protocol: bool) {
        state.stopped = true;
        let active = unsafe { zc_broker_disable() } != 0;
        let _ = std::fs::remove_file(&self.0.armed);
        let _ = std::fs::remove_file(self.0.armed.with_file_name("SOURCE"));
        let _ = std::fs::write(self.0.armed.with_file_name("BLOCKED"), b"restart trial to rearm\n");
        if protocol && active {
            eprintln!("FATAL unsupported release protocol while lease active");
            exit(1);
        }
    }
    pub fn disarm(&self) { self.stop_locked(&mut self.0.state.lock().unwrap(), false); }
    pub fn disarm_protocol(&self) { self.stop_locked(&mut self.0.state.lock().unwrap(), true); }
    // Authorization is process-scoped. Selection is replaceable; a source
    // epoch is revoked without revoking ARM or releasing a GPU read early.
    fn suspend_locked(&self, state: &mut Selection) {
        unsafe { zc_broker_forget_live() };
        state.selected = None;
        if let Err(e) = std::fs::remove_file(self.0.armed.with_file_name("SOURCE")) {
            if e.kind() != std::io::ErrorKind::NotFound {
                self.stop_locked(state, false);
            }
        }
    }
    fn suspend(&self) {
        let mut s = self.0.state.lock().unwrap();
        if !s.stopped { self.suspend_locked(&mut s); }
    }
    pub fn no_frame(&self, token: u64) {
        let s = self.0.state.lock().unwrap();
        if s.selected == Some(token) && !s.stopped {
            // Same authorized source, unsupported layout: preserve an existing
            // immutable pin, but never offer an earlier unpinned publication.
            unsafe { zc_broker_forget_live() };
        }
    }
    pub fn track_toplevel(&self, token: u64, eligible: bool) {
        let mut s = self.0.state.lock().unwrap();
        if eligible { s.eligible.insert(token); } else { s.eligible.remove(&token); }
        if s.eligible.len() > 1 && s.selected.is_some() {
            self.suspend_locked(&mut s);
            eprintln!("CAPTURE_SUSPEND ambiguous game toplevel");
        }
    }
    pub fn source_lost(&self, token: u64) {
        let mut s = self.0.state.lock().unwrap();
        if s.selected == Some(token) && !s.stopped {
            self.suspend_locked(&mut s);
            eprintln!("CAPTURE_SUSPEND source_lost");
        }
    }
    // All selection/alias changes and publication serialize here. The broker never
    // enters this lock; release waits do not hold it.
    pub fn publish(&self, token: u64, allocation: &Allocation) -> Option<u64> {
        let mut s = self.0.state.lock().unwrap();
        match s.publication(token) {
            Publication::Reject => return None,
            Publication::Bind => {
                if !self.0.armed.is_file() { return None; }
                if std::fs::OpenOptions::new().write(true).create_new(true)
                    .open(self.0.armed.with_file_name("SOURCE")).is_err() {
                    self.stop_locked(&mut s, false);
                    eprintln!("CAPTURE_STOP cannot create source epoch");
                    return None;
                }
                s.selected = Some(token);
                eprintln!("SELECTED_SOURCE token={token} app={:?}", self.app());
            }
            Publication::Existing => {}
        }
        let generation = self.next();
        let commit_ns = unsafe { zc_now_ns() };
        match unsafe { zc_broker_publish(allocation.slot, generation, commit_ns) } {
            0 => Some(generation),
            1 => { self.stop_locked(&mut s, false); None }
            _ => { eprintln!("FATAL reattach of leased allocation"); exit(1); }
        }
    }
    pub fn note_plane(&self, key: Key) -> bool {
        let mut s = self.0.state.lock().unwrap();
        if unsafe { zc_broker_alias(key.0, key.1) } < 0 {
            eprintln!("FATAL alias registered while leased");
            exit(1);
        }
        if s.seen.len() >= 4096 {
            self.stop_locked(&mut s, false);
            return false;
        }
        if let Some(alias) = s.seen.get_mut(&key) { *alias = true; false }
        else { s.seen.insert(key, false); true }
    }
    pub fn register(&self, fd: &OwnedFd, key: Key, stride: u32, offset: u32, modifier: u64) -> Option<Allocation> {
        let s = self.0.state.lock().unwrap();
        if s.stopped || s.seen.get(&key) != Some(&false) { return None; }
        let slot = unsafe { zc_broker_register(fd.as_raw_fd(), stride, offset, modifier, key.0, key.1, crate::deferred::fd()) };
        if slot >= 0 { Some(Allocation { slot, key, shared: self.clone() }) } else { None }
    }
}

pub struct Allocation { slot: i32, key: Key, shared: Shared }
impl Allocation {
    pub fn retire(&self) -> bool {
        match unsafe { zc_broker_retire(self.slot) } {
            0 => false, 1 => true,
            _ => { eprintln!("FATAL duplicate/invalid release"); exit(1); }
        }
    }
    pub fn slot(&self) -> i32 { self.slot }
    pub fn destroy(self) { drop(self); }
    pub fn invalidate(&self) {
        if unsafe { zc_broker_alias(self.key.0, self.key.1) } < 0 {
            eprintln!("FATAL ambiguous owner of leased allocation");
            exit(1);
        }
    }
}
impl Drop for Allocation {
    fn drop(&mut self) {
        if self.slot >= 0 && unsafe { zc_broker_unregister(self.slot) } != 0 {
            // No release is legal for a destroyed protocol object. The broker
            // keeps the original storage pinned until the real completion.
            self.shared.suspend();
            eprintln!("CAPTURE_SUSPEND producer destroyed pinned buffer; draining");
        }
    }
}
pub fn active() -> bool { unsafe { zc_broker_active() != 0 } }
pub fn summary() { unsafe { zc_broker_summary() }; }

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::{fd::FromRawFd, unix::fs::MetadataExt}};
    #[test]
    fn source_loss_does_not_end_authorized_process() {
        let dir = std::env::temp_dir().join(format!("zc-authority-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let arm = dir.join("ARM");
        let marker = dir.join("SOURCE");
        fs::write(&arm, "").unwrap();
        let path = CString::new(dir.join("socket").as_os_str().as_encoded_bytes()).unwrap();
        let fd = unsafe { crate::zc_listen(path.as_ptr()) };
        assert!(fd >= 0);
        crate::deferred::init().unwrap();
        let shared = Shared::new(unsafe { OwnedFd::from_raw_fd(fd) }, arm.clone(), "test.app".into());
        let file = fs::File::create(dir.join("bo")).unwrap();
        let meta = file.metadata().unwrap();
        let key = (meta.dev(), meta.ino());
        assert!(shared.note_plane(key));
        let fd: OwnedFd = file.into();
        let a = shared.register(&fd, key, 5504, 0, 0x0100000000000002).unwrap();
        shared.track_toplevel(1, true);
        assert!(shared.publish(1, &a).is_some() && marker.exists());
        shared.no_frame(1);
        assert!(arm.exists() && marker.exists());
        shared.source_lost(1);
        assert!(arm.exists() && !marker.exists());
        shared.track_toplevel(1, false);
        shared.track_toplevel(2, true);
        assert!(shared.publish(2, &a).is_some() && marker.exists());
        shared.track_toplevel(3, true);
        assert!(arm.exists() && !marker.exists());
        assert!(shared.publish(2, &a).is_none());
        shared.track_toplevel(3, false);
        assert!(shared.publish(2, &a).is_some() && marker.exists());
        shared.disarm();
        assert!(!arm.exists() && !marker.exists());
        assert!(shared.publish(2, &a).is_none());
        drop(a);
        fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn publication_requires_one_eligible_source_and_live_authority() {
    let mut s = Selection::default();
    assert_eq!(s.publication(1), Publication::Reject);
    s.eligible.insert(1);
    assert_eq!(s.publication(1), Publication::Bind);
    s.selected = Some(1);
    assert_eq!(s.publication(1), Publication::Existing);
    s.eligible.insert(2);
    assert_eq!(s.publication(1), Publication::Reject);
    s.eligible.remove(&1);
    assert_eq!(s.publication(2), Publication::Reject);
    s.selected = None;
    assert_eq!(s.publication(2), Publication::Bind);
    s.stopped = true;
    assert_eq!(s.publication(2), Publication::Reject);
}
