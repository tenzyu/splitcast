//! Read-only subscription authority for the isolated local receiver.
use super::RecordingSource;
use anyhow::{Context, Result, ensure};
use splitcast_zero_reactive::{Access, Error, Resource, Retirement};
use std::{
    fs::{self, File},
    io::Read,
    num::NonZeroU16,
    path::{Path, PathBuf},
};

pub struct LocalReceiver {
    dir: PathBuf,
    initial: Owner,
}
impl RecordingSource for LocalReceiver {
    fn recording_port(&self) -> splitcast_zero_reactive::Result<NonZeroU16> {
        let current = owner(&self.dir).map_err(|e| Error::rejected(e.to_string()))?;
        if current != self.initial {
            return Err(Error::rejected("receiver changed"));
        }
        Ok(current.port)
    }
}
impl Resource for LocalReceiver {
    type Inputs = ();
    type Props = PathBuf;
    fn mount(dir: &PathBuf, _: &(), _: &Access<'_>) -> splitcast_zero_reactive::Result<Self> {
        Ok(Self {
            dir: dir.clone(),
            initial: owner(dir).map_err(|e| Error::rejected(e.to_string()))?,
        })
    }
    fn retire(
        &mut self,
        _: &PathBuf,
        _: &(),
        _: &Access<'_>,
    ) -> splitcast_zero_reactive::Result<Retirement> {
        Ok(Retirement::Ready)
    }
}

// A durable log alone could refer to a reused port. Pin the listening socket
// as well as the process and run directory before accepting a new take.
#[derive(Eq, PartialEq)]
struct Owner {
    pid: u32,
    port: NonZeroU16,
    inode: u64,
}
fn owner(dir: &Path) -> Result<Owner> {
    let pid = fs::read_to_string(dir.join("receiver.pid"))?
        .trim()
        .parse::<u32>()?;
    let proc = PathBuf::from(format!("/proc/{pid}"));
    ensure!(
        fs::read_link(proc.join("cwd"))? == dir.canonicalize()?,
        "wrong receiver run"
    );
    let mut log = Vec::new();
    File::open(dir.join("receiver.stderr.log"))?
        .take(65536)
        .read_to_end(&mut log)?;
    let port = String::from_utf8_lossy(&log)
        .lines()
        .find_map(|l| l.strip_prefix("Local media stream listening on tcp://127.0.0.1:"))
        .context("missing listener")?
        .parse::<NonZeroU16>()?;
    let addr = format!("0100007F:{:04X}", port.get());
    let inode = fs::read_to_string("/proc/net/tcp")?
        .lines()
        .find_map(|line| {
            let fields: Vec<_> = line.split_whitespace().collect();
            (fields.get(1) == Some(&addr.as_str()) && fields.get(3) == Some(&"0A"))
                .then(|| fields.get(9)?.parse::<u64>().ok())
                .flatten()
        })
        .context("listener closed")?;
    let socket = PathBuf::from(format!("socket:[{inode}]"));
    ensure!(
        fs::read_dir(proc.join("fd"))?
            .flatten()
            .any(|entry| fs::read_link(entry.path()).is_ok_and(|p| p == socket)),
        "wrong listener owner"
    );
    Ok(Owner { pid, port, inode })
}
