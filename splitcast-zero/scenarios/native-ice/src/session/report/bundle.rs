use anyhow::{Context, Result, ensure};
use serde_json::Value;
use splitcast_zero_transport::SshPeer;
use std::{
    fs::{self, File, OpenOptions},
    os::unix::{fs::OpenOptionsExt, process::CommandExt},
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const MAX_ARCHIVE: libc::rlim_t = 100 * 1024 * 1024;
const SCRIPT: &str = include_str!("../../bundle.py");

fn wait(child: &mut Child, timeout: Duration) -> Result<()> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), "evidence subprocess exited: {status}");
            return Ok(());
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("evidence subprocess deadline");
        }
        thread::sleep(Duration::from_millis(50));
    }
}

pub(crate) fn collect(ssh: &SshPeer, run_id: &str, dir: &Path, decode: bool, production: bool, seconds: u64) -> Result<Value> {
    ensure!((3..=crate::session::MAX_PRODUCT_SECONDS).contains(&seconds), "evidence duration outside bound");
    let scale = seconds.div_ceil(600);
    let archive_limit = MAX_ARCHIVE * scale;
    let mode = if decode { "decode" } else { "partial" };
    let scope = if production { "production" } else { "raw" };
    let command = format!("python3 -u -c '{}' archive {run_id} {mode} {scope} {seconds}", SCRIPT.replace('\'', "'\\''"));
    let pending = dir.join("remote-evidence.tar.partial");
    let file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&pending)?;
    let mut cmd = crate::session::resources::transport::ssh::command(ssh, &command);
    cmd.stdin(Stdio::null()).stdout(Stdio::from(file)).stderr(Stdio::inherit());
    // SAFETY: only an async-signal-safe libc call in the child before exec.
    unsafe {
        cmd.pre_exec(move || {
            let limit = libc::rlimit { rlim_cur: archive_limit, rlim_max: archive_limit };
            if libc::setrlimit(libc::RLIMIT_FSIZE, &limit) == 0 { Ok(()) }
            else { Err(std::io::Error::last_os_error()) }
        });
    }
    let mut child = cmd.spawn()?;
    wait(&mut child, Duration::from_secs(480 * scale)).context("collect remote run evidence")?;
    File::open(&pending)?.sync_all()?;
    let path = dir.join("remote-evidence.tar");
    fs::rename(&pending, &path)?;
    File::open(dir)?.sync_all()?;
    let check = dir.join("remote-evidence.json");
    let file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&check)?;
    let mut verifier = Command::new("python3").args(["-c", SCRIPT, "verify", run_id])
        .arg(&path).arg(scope).arg(seconds.to_string()).process_group(0).stdin(Stdio::null()).stdout(Stdio::from(file))
        .stderr(Stdio::inherit()).spawn()?;
    wait(&mut verifier, Duration::from_secs(30 * scale)).context("verify collected run evidence")?;
    let metadata = fs::metadata(&check)?;
    ensure!(metadata.len() <= 1024 * 1024, "oversized evidence report");
    let report = serde_json::from_reader(File::open(&check)?)?;
    File::open(&check)?.sync_all()?;
    Ok(report)
}
