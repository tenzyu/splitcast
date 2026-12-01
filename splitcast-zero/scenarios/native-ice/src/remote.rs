//! Scenario-owned remote recording dependencies, resolved before gameplay starts.
use anyhow::{Context, Result, ensure};
use splitcast_zero_transport::SshPeer;
use std::{process::{Command, Stdio}, thread, time::{Duration, Instant}};

fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn with_tools(path: &str, command: &str) -> String {
    if path.is_empty() { return command.to_owned(); }
    format!("export PATH={}:\"$PATH\"; {command}", quote(path))
}

pub(crate) fn command(ssh: &SshPeer, script: &str) -> Command {
    ssh.command(&with_tools(&std::env::var("ZC_REMOTE_TOOL_PATH").unwrap_or_default(), script))
}

pub(crate) fn preflight(ssh: &SshPeer) -> Result<()> {
    let receiver = std::env::var("ZC_PEER_RECEIVER").unwrap_or_default();
    ensure!(receiver.is_empty() || std::path::Path::new(&receiver).is_absolute(),
        "ZC_PEER_RECEIVER must be absolute");
    let receiver = if receiver.is_empty() {
        "\"$HOME/.local/share/cargo/bin/flestr-receiver\"".to_owned()
    } else { quote(&receiver) };
    let script = format!("set -e; command -v python3; command -v ffmpeg; command -v ffprobe; test -x {receiver}; test -r \"$HOME/.local/share/splitcast-zero/local.key\"; test -r \"$HOME/.local/share/splitcast-zero/peer.pub\"");
    let mut child = command(ssh, &script).stdin(Stdio::null()).spawn().context("remote tool preflight")?;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), "remote tools, pinned receiver or key files unavailable (check ZC_REMOTE_TOOL_PATH and ZC_PEER_RECEIVER)");
            return Ok(());
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("remote tool preflight timed out");
        }
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn remote_tool_path_is_shell_quoted() {
    assert_eq!(with_tools("", "python3"), "python3");
    assert_eq!(with_tools("/test/a'b", "python3"), "export PATH='/test/a'\\''b':\"$PATH\"; python3");
}
