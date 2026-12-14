//! Real descriptor identity fixture; no capture authority or GPU is launched.
use splitcast_zero_reactive::{Access, App, Resource, Result, Retirement, State};
use splitcast_zero_capture_lease::Epoch;
use std::{path::PathBuf, sync::Arc, fs, os::unix::fs::DirBuilderExt};

/// Identity is observed outside render. A SOURCE replacement must produce
/// a new generation or remove the declaration. This is not ARM authority.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthorizedSource {
    pub directory: PathBuf,
    pub generation: u64,
}

pub struct CaptureEpoch(pub Arc<Epoch>);
impl Resource for CaptureEpoch {
    type Props = AuthorizedSource;
    type Inputs = ();
    fn mount(p: &Self::Props, _: &(), _: &Access<'_>) -> Result<Self> {
        Ok(Self(Epoch::open(&p.directory)?))
    }
    fn retire(&mut self, _: &Self::Props, _: &Self::Inputs, _: &Access<'_>) -> Result<Retirement> {
        // Only our held epoch descriptors retire; launcher authorization is external.
        Ok(Retirement::Ready)
    }
}

    #[test]
    fn real_capture_epoch_mount_replace_and_unmount_without_gpu() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("zc-reactive-epoch-{}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&dir)?;
        struct Cleanup(PathBuf);
        impl Drop for Cleanup { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }
        let _cleanup = Cleanup(dir.clone());
        fs::write(dir.join("ARM"), "")?;
        fs::write(dir.join("SOURCE"), "")?;
        let state = State::new(Some(AuthorizedSource { directory: dir.clone(), generation: 1 }));
        let mut app = App::new(|s| {
            let desired = s.read(&state);
            desired.map(|p| s.resource::<CaptureEpoch>("epoch", p, ())).transpose()
        });
        app.flush()?;
        let reference = app.output().unwrap().as_ref().unwrap().clone();
        let first = app.get(&reference)?.0.clone();
        assert!(first.is_current());
        app.flush()?;
        assert!(Arc::ptr_eq(&first, &app.get(&reference)?.0));
        // Keep old SOURCE FD alive to make replacement observable.
        fs::remove_file(dir.join("SOURCE"))?;
        fs::write(dir.join("SOURCE"), "")?;
        assert!(!first.is_current());
        app.set(&state, Some(AuthorizedSource { directory: dir.clone(), generation: 2 }))?;
        assert!(app.get(&reference)?.0.is_current());
        assert!(!Arc::ptr_eq(&first, &app.get(&reference)?.0));
        app.set(&state, None)?;
        assert_eq!(app.runtime().mounted_len(), 0);
        assert!(dir.join("ARM").exists(), "observer must not revoke external authority");
        app.shutdown()?;
        Ok(())
    }

#[test]
fn actual_driver_affine_owner_releases_socket_fd() -> Result<()> {
    use flestr::net::{Driver, DEFAULT_BUFFER_BYTES};
    use std::{net::UdpSocket, os::{fd::AsRawFd, unix::fs::MetadataExt}};
    use splitcast_zero_reactive::Transfer;
    let tx = UdpSocket::bind("127.0.0.1:0")?;
    let rx = UdpSocket::bind("127.0.0.1:0")?;
    let inode = fs::metadata(format!("/proc/self/fd/{}", tx.as_raw_fd()))?.ino();
    let driver = Driver::from_socket(tx, rx.local_addr()?, DEFAULT_BUFFER_BYTES)
        .map_err(|e| splitcast_zero_reactive::Error::new(e.to_string()))?;
    let mut transfer = Transfer::new(driver);
    let driver = transfer.take()?;
    assert!(transfer.take().is_err());
    let target = PathBuf::from(format!("socket:[{inode}]"));
    let owns = || -> Result<bool> {
        Ok(fs::read_dir("/proc/self/fd")?.filter_map(|e| e.ok())
            .filter_map(|e| fs::read_link(e.path()).ok()).any(|p| p == target))
    };
    assert!(owns()?);
    drop(driver);
    assert!(!owns()?);
    Ok(())
}
