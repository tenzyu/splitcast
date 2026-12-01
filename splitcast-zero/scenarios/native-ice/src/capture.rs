//! The capture authorization owner is the launcher, not the media consumer.
//! Closing its control pipe revokes ARM without signalling the game.
use anyhow::{Context, Result, ensure};
use splitcast_zero_capture_lease::Epoch;
use std::{
    fs::{DirBuilder, OpenOptions},
    os::unix::{fs::{DirBuilderExt, MetadataExt, OpenOptionsExt}, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, atomic::{AtomicBool, Ordering}},
    thread,
    time::{Duration, Instant},
};

pub(crate) struct Capture {
    launcher: Child,
    dir: PathBuf,
    runtime: PathBuf,
}

impl Capture {
    pub(crate) fn launch(run: &Path) -> Result<Self> {
        let runtime = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR")?)
            .join("splitcast-zero-obs");
        ensure!(!runtime.exists(), "close the previous capture-enabled osu! first; no takeover");
        let dir = run.join("capture");
        DirBuilder::new().mode(0o700).create(&dir)?;
        let log = OpenOptions::new().write(true).create_new(true).mode(0o600)
            .open(dir.join("launcher.log"))?;
        let launcher = Command::new("osu-lazer-capture")
            .arg("--managed").env("ZC_LAUNCH_EVIDENCE", &dir)
            .process_group(0).stdin(Stdio::piped())
            .stdout(Stdio::from(log.try_clone()?)).stderr(Stdio::from(log)).spawn()
            .context("start matching osu-lazer-capture launcher")?;
        Ok(Self { launcher, dir, runtime })
    }

    pub(crate) fn ready(&mut self, stop: &AtomicBool) -> Result<Arc<Epoch>> {
        let deadline = Instant::now() + Duration::from_secs(90);
        println!("Start the isolated fullscreen replay/menu in osu!; waiting for an eligible source.");
        loop {
            ensure!(!stop.load(Ordering::Relaxed), "operator cancelled capture startup");
            ensure!(self.launcher.try_wait()?.is_none(), "capture launcher exited before readiness");
            ensure!(!self.runtime.join("BLOCKED").exists(), "capture authority blocked");
            if let Ok(epoch) = Epoch::open(&self.runtime) {
                if let (Ok(owner), Ok(metadata)) = (
                    std::fs::read_to_string(self.dir.join("authorization-owned")),
                    std::fs::metadata(&self.runtime),
                ) {
                    if owner.trim() == format!("{}:{}", metadata.dev(), metadata.ino()) && epoch.is_current() {
                        return Ok(epoch);
                    }
                }
            }
            ensure!(Instant::now() < deadline, "capture source readiness deadline");
            thread::sleep(Duration::from_millis(50));
        }
    }

    pub(crate) fn process_group(&self) -> u32 { self.launcher.id() }

    pub(crate) fn release(&mut self) -> Result<()> {
        drop(self.launcher.stdin.take());
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if self.dir.join("authorization-released").is_file() &&
                !self.runtime.join("ARM").exists() { return Ok(()); }
            if self.launcher.try_wait()?.is_some() && !self.runtime.exists() { return Ok(()); }
            ensure!(Instant::now() < deadline, "capture authorization release unconfirmed");
            thread::sleep(Duration::from_millis(25));
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        // This is not a child to kill or wait for: the game is user-owned.
        drop(self.launcher.stdin.take());
        let _ = self.launcher.try_wait();
    }
}
