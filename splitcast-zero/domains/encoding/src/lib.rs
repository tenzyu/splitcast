//! R10 consumer-side ownership boundary. No scheduler, GPU copy or network.
#![cfg(target_os = "linux")]

#[cfg(feature = "vaapi")]
pub mod vaapi;

use std::{
    ffi::{CString, c_char},
    fs::{self, File, Metadata, OpenOptions},
    io::{self, ErrorKind},
    os::{
        fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd},
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    sync::Arc,
};

const MAX_WAIT_NS: u64 = 6_000_000;
// Linux UAPI: retain inode identity without opening marker contents.
const O_PATH: i32 = 0o10000000;
const O_NOFOLLOW: i32 = 0o400000;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Frame {
    pub session: u64,
    pub generation: u64,
    pub device: u64,
    pub inode: u64,
    pub commit_ns: u64,
    pub admission_ns: u64,
    pub modifier: u64,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub offset: u32,
    pub format: u32,
    pub version: u32,
}
const _: () = assert!(std::mem::size_of::<Frame>() == 80);

unsafe extern "C" {
    fn getuid() -> u32;
    fn zc_now_ns() -> u64;
    fn zc_connect(path: *const c_char) -> i32;
    fn zc_request_frame(s: i32, session: u64, generation: u64, deadline_ns: u64) -> i32;
    fn zc_request_frame_sync(s: i32, session: u64, generation: u64, deadline_ns: u64) -> i32;
    fn zc_receive(s: i32, frame: *mut Frame, fd: *mut i32, deadline_ns: u64) -> i32;
    fn zc_no_read(s: i32) -> i32;
    fn zc_begin_read(s: i32) -> i32;
    fn zc_done(s: i32, fence: i32) -> i32;
    #[cfg(any(feature = "vaapi", test))]
    fn zc_done_sync(s: i32) -> i32;
    fn zc_pin_alive(s: i32) -> i32;
}

/// R10 CLOCK_MONOTONIC, not a media PTS or a cross-host timestamp.
pub fn now_ns() -> u64 {
    unsafe { zc_now_ns() }
}

fn revoked() -> io::Error {
    io::Error::new(ErrorKind::PermissionDenied, "R10 source epoch revoked")
}

fn same(a: &Metadata, b: &Metadata) -> bool {
    a.dev() == b.dev() && a.ino() == b.ino()
}

fn valid(meta: &Metadata, directory: bool) -> bool {
    meta.uid() == unsafe { getuid() }
        && if directory {
            meta.is_dir() && meta.mode() & 0o077 == 0
        } else {
            meta.is_file()
        }
}

fn retain(path: &Path, directory: bool) -> io::Result<File> {
    let file = OpenOptions::new().read(true)
        .custom_flags(O_PATH | O_NOFOLLOW).open(path)?;
    let meta = file.metadata()?;
    let live = fs::symlink_metadata(path)?;
    if !valid(&meta, directory) || !valid(&live, directory) || !same(&meta, &live) {
        return Err(revoked());
    }
    Ok(file)
}

fn current(file: &File, path: &Path, directory: bool) -> bool {
    file.metadata().ok().zip(fs::symlink_metadata(path).ok())
        .is_some_and(|(held, live)| valid(&held, directory)
            && valid(&live, directory) && same(&held, &live))
}

/// Consumer identity for a single authorized ARM/SOURCE pair. Holding marker
/// inodes prevents a rapid unlink/recreate from reusing their identity.
pub struct Epoch {
    dir: PathBuf,
    directory: File,
    arm: File,
    source: File,
}

impl Epoch {
    pub fn open(dir: impl AsRef<Path>) -> io::Result<Arc<Self>> {
        let dir = dir.as_ref().to_owned();
        let epoch = Arc::new(Self {
            directory: retain(&dir, true)?,
            arm: retain(&dir.join("ARM"), false)?,
            source: retain(&dir.join("SOURCE"), false)?,
            dir,
        });
        epoch.is_current().then_some(epoch).ok_or_else(revoked)
    }

    pub fn is_current(&self) -> bool {
        current(&self.directory, &self.dir, true)
            && current(&self.arm, &self.dir.join("ARM"), false)
            && current(&self.source, &self.dir.join("SOURCE"), false)
    }

    /// One demand, no retry, no queue, no internal clock or polling loop.
    /// previous is the last successfully admitted frame in this same epoch.
    /// A broker miss is None; revocation is an error and must clear held media.
    pub fn acquire(self: &Arc<Self>, previous: Option<&Frame>, deadline_ns: u64)
        -> io::Result<Option<Offered>>
    {
        self.acquire_mode(previous, deadline_ns, false)
    }

    /// Opt in to the synchronous completion capability. An old broker
    /// rejects the request before R; never silently downgrade.
    pub fn acquire_synchronized(self: &Arc<Self>, previous: Option<&Frame>, deadline_ns: u64)
        -> io::Result<Option<Offered>>
    {
        self.acquire_mode(previous, deadline_ns, true)
    }

    fn acquire_mode(self: &Arc<Self>, previous: Option<&Frame>, deadline_ns: u64, synchronized: bool)
        -> io::Result<Option<Offered>>
    {
        if !self.is_current() { return Err(revoked()); }
        let start = now_ns();
        if start == 0 || deadline_ns <= start || deadline_ns - start > MAX_WAIT_NS {
            return Err(io::Error::new(ErrorKind::InvalidInput, "invalid R10 demand deadline"));
        }
        let path = CString::new(self.dir.join("socket").as_os_str().as_encoded_bytes())
            .map_err(|_| io::Error::new(ErrorKind::InvalidInput, "NUL in socket path"))?;
        let raw = unsafe { zc_connect(path.as_ptr()) };
        if raw < 0 {
            return if self.is_current() { Ok(None) } else { Err(revoked()) };
        }
        // SAFETY: zc_connect returns a newly owned FD on success.
        let conn = unsafe { OwnedFd::from_raw_fd(raw) };
        let (session, generation) = previous.map_or((0, 0), |f| (f.session, f.generation));
        let mut frame = Frame::default();
        let mut fd = -1;
        let requested = unsafe {
            if synchronized { zc_request_frame_sync(raw, session, generation, deadline_ns) }
            else { zc_request_frame(raw, session, generation, deadline_ns) }
        };
        let got = if requested == 0 {
            unsafe { zc_receive(raw, &mut frame, &mut fd, deadline_ns) }
        } else { -1 };
        // zc_receive owns validation and closes invalid ancillary FDs.
        let dmabuf = (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) });
        let authorized = self.is_current();
        let newer = previous.is_none_or(|p|
            frame.session == p.session && frame.generation > p.generation);
        if got != 1 || dmabuf.is_none() || !authorized || !newer || now_ns() >= deadline_ns {
            // No R was sent. EOF is a valid no-read cancellation, and C is
            // best effort. Wire v3 does not distinguish ordinary EOF/miss
            // from all receive errors; do not invent a finer classification.
            unsafe { zc_no_read(raw) };
            return if authorized { Ok(None) } else { Err(revoked()) };
        }
        Ok(Some(Offered {
            lease: Some(Lease { conn, dmabuf: dmabuf.unwrap(), frame, epoch: self.clone(), synchronized }),
            deadline_ns,
        }))
    }
}

struct Lease {
    conn: OwnedFd,
    dmabuf: OwnedFd,
    frame: Frame,
    epoch: Arc<Epoch>,
    synchronized: bool,
}

impl Lease {
    fn current(&self) -> bool {
        self.epoch.is_current() && unsafe { zc_pin_alive(self.conn.as_raw_fd()) } == 1
    }
}

/// A grant, not permission to touch GPU pixels. The DMA-BUF is deliberately
/// private until R is sent. Drop before R sends C (no GPU read).
pub struct Offered {
    lease: Option<Lease>,
    deadline_ns: u64,
}

impl Offered {
    pub fn frame(&self) -> &Frame {
        &self.lease.as_ref().expect("live offer").frame
    }

    #[cfg(feature = "vaapi")]
    pub(crate) fn synchronized(&self) -> bool { self.lease.as_ref().expect("live offer").synchronized }
    pub fn begin(mut self) -> io::Result<Reading> {
        let lease = self.lease.as_ref().expect("live offer");
        if !lease.current() { return Err(revoked()); }
        if now_ns() >= self.deadline_ns {
            return Err(io::Error::new(ErrorKind::TimedOut, "offer expired before GPU read"));
        }
        if unsafe { zc_begin_read(lease.conn.as_raw_fd()) } != 0 {
            return Err(io::Error::new(ErrorKind::BrokenPipe, "R10 begin-read failed"));
        }
        Ok(Reading { lease: self.lease.take().unwrap() })
    }
}

impl Drop for Offered {
    fn drop(&mut self) {
        if let Some(lease) = &self.lease {
            unsafe { zc_no_read(lease.conn.as_raw_fd()) };
        }
    }
}

/// R was sent. No C path exists in this state. If the caller abandons this
/// lease, the socket closes and the broker quarantines rather than forwarding
/// a fabricated release. Revocation does not remove the duty to finish reads.
#[must_use = "prove final GPU completion or quarantine the lease"]
pub struct Reading {
    lease: Lease,
}

impl Reading {
    pub fn frame(&self) -> &Frame { &self.lease.frame }
    pub fn is_current(&self) -> bool { self.lease.current() }

    /// Check again immediately before submitting GPU work, and before
    /// publishing derived media. A caller must not cache this permission.
    /// The epoch check is not an atomic barrier with an external GPU queue.
    pub fn dma_buf(&self) -> io::Result<BorrowedFd<'_>> {
        if !self.is_current() { return Err(revoked()); }
        Ok(self.lease.dmabuf.as_fd())
    }

    /// Final read completion, even if the source epoch was revoked meanwhile.
    /// The broker validates a signaled sync_file before releasing the BO.
    ///
    /// # Safety
    /// fence must be a genuine GPU completion sync_file covering every read
    /// of this allocation, including asynchronous import/conversion readers.
    /// No future reads may be submitted. A fabricated or unrelated fence is
    /// invalid. Keep any native import alive until its GPU use has finished.
    pub unsafe fn finish(self, fence: BorrowedFd<'_>) -> io::Result<()> {
        if unsafe { zc_done(self.lease.conn.as_raw_fd(), fence.as_raw_fd()) } != 0 {
            return Err(io::Error::new(ErrorKind::BrokenPipe, "R10 fence transfer failed; fail closed"));
        }
        Ok(())
    }

    /// A negotiated, trusted synchronous consumer has completed every GPU
    /// read and destroyed the import. No future use may be submitted.
    /// This is not a synthetic sync_file and is not available to legacy leases.
    /// # Safety
    /// Caller must have successful backend synchronization for all reads of
    /// this BO, and must not retain any asynchronous native reader.
    #[cfg(any(feature = "vaapi", test))]
    pub(crate) unsafe fn finish_synchronized(self) -> io::Result<()> {
        if !self.lease.synchronized {
            return Err(io::Error::new(ErrorKind::InvalidInput, "synchronous completion was not negotiated"));
        }
        if unsafe { zc_done_sync(self.lease.conn.as_raw_fd()) } != 0 {
            return Err(io::Error::new(ErrorKind::BrokenPipe, "synchronous completion transfer failed; quarantine"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs::DirBuilder,
        io::Read,
        os::unix::{fs::DirBuilderExt, net::UnixStream},
        sync::atomic::{AtomicU64, Ordering},
        time::Duration,
    };
    static NEXT: AtomicU64 = AtomicU64::new(0);
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("zc-encoding-{}-{}",
                std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            DirBuilder::new().mode(0o700).create(&dir).unwrap();
            fs::write(dir.join("ARM"), []).unwrap();
            fs::write(dir.join("SOURCE"), []).unwrap();
            Self(dir)
        }
        fn epoch(&self) -> Arc<Epoch> { Epoch::open(&self.0).unwrap() }
        fn offer(&self) -> (Offered, UnixStream) {
            // Synthetic control channel only; no DMA-BUF or GPU is exercised.
            let (client, peer) = UnixStream::pair().unwrap();
            peer.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
            let offer = Offered {
                lease: Some(Lease { conn: client.into(),
                    dmabuf: File::open("/dev/null").unwrap().into(),
                    frame: Frame::default(), epoch: self.epoch(), synchronized: false }),
                deadline_ns: now_ns() + 1_000_000_000,
            };
            (offer, peer)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
    }

    #[test]
    fn source_recreation_revokes_held_epoch_without_disarming_process() {
        let f = Fixture::new();
        let old = f.epoch();
        fs::remove_file(f.0.join("SOURCE")).unwrap();
        assert!(!old.is_current());
        fs::write(f.0.join("SOURCE"), []).unwrap();
        assert!(!old.is_current());
        assert!(f.epoch().is_current());
        assert!(f.0.join("ARM").exists());
    }

    #[test]
    fn symlink_marker_is_not_authorization() {
        let f = Fixture::new();
        fs::remove_file(f.0.join("SOURCE")).unwrap();
        std::os::unix::fs::symlink("ARM", f.0.join("SOURCE")).unwrap();
        assert!(Epoch::open(&f.0).is_err());
    }

    #[test]
    fn no_read_drop_sends_only_c() {
        let f = Fixture::new();
        let (offer, mut peer) = f.offer();
        drop(offer);
        let mut bytes = Vec::new();
        peer.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"C");
    }

    #[test]
    fn read_drop_never_claims_no_read_or_completion() {
        let f = Fixture::new();
        let (offer, mut peer) = f.offer();
        let reading = offer.begin().unwrap();
        assert!(reading.dma_buf().is_ok());
        fs::remove_file(f.0.join("SOURCE")).unwrap();
        assert!(!reading.is_current());
        assert!(reading.dma_buf().is_err());
        drop(reading);
        let mut bytes = Vec::new();
        peer.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"R");
    }

    #[test]
    fn synchronous_completion_requires_negotiated_lease() {
        let f = Fixture::new();
        let (offer, mut peer) = f.offer();
        assert!(unsafe { offer.begin().unwrap().finish_synchronized() }.is_err());
        let mut bytes = Vec::new();
        peer.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"R");
        let (mut offer, mut peer) = f.offer();
        offer.lease.as_mut().unwrap().synchronized = true;
        unsafe { offer.begin().unwrap().finish_synchronized().unwrap(); }
        let mut bytes = Vec::new();
        peer.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"RS");
    }

    #[test]
    fn expired_offer_never_begins_gpu_read() {
        let f = Fixture::new();
        let (mut offer, mut peer) = f.offer();
        offer.deadline_ns = 0;
        assert!(offer.begin().is_err());
        let mut bytes = Vec::new();
        peer.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"C");
    }

    #[test]
    fn revoked_offer_never_begins_gpu_read() {
        let f = Fixture::new();
        let (offer, mut peer) = f.offer();
        fs::remove_file(f.0.join("SOURCE")).unwrap();
        assert!(offer.begin().is_err());
        let mut bytes = Vec::new();
        peer.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"C");
    }

    #[test]
    fn invalid_deadline_is_rejected_before_connect() {
        let f = Fixture::new();
        assert!(f.epoch().acquire(None, 0).is_err());
        assert!(f.epoch().acquire(None, now_ns() + 1_000_000_000).is_err());
    }
}
