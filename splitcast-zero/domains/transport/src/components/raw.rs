use crate::SshPeer;
use anyhow::{Context, Result, ensure};
use std::{
    io::{BufRead, BufReader, Read},
    process::{Child, ExitStatus, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};

pub(crate) struct Recorder {
    child: Child,
    lines: Receiver<String>,
    run_id: String,
    max_bytes: u64,
    drain_timeout: Duration,
}

impl Recorder {
    pub(crate) fn start(ssh: &SshPeer, run_id: &str, seconds: u64, max_bytes: u64) -> Result<Self> {
        ensure!(
            run_id.len() == 32
                && run_id
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "invalid recorder run identity"
        );
        let script = include_str!("record-receiver.py");
        let command = format!(
            "python3 -u -c '{}' {run_id} {seconds} {max_bytes}",
            script.replace('\'', "'\\''")
        );
        let child = super::ssh::command(ssh, &command)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        let mut recorder = Self::from_child(child, run_id, max_bytes)?;
        recorder.drain_timeout = Duration::from_secs(12 * seconds.div_ceil(600));
        Ok(recorder)
    }

    fn from_child(mut child: Child, run_id: &str, max_bytes: u64) -> Result<Self> {
        let stdout = child
            .stdout
            .take()
            .context("missing recorder control stdout")?;
        let (tx, lines) = mpsc::sync_channel(2);
        thread::spawn(move || {
            let mut stdout = BufReader::new(stdout);
            for _ in 0..2 {
                let mut line = String::new();
                match (&mut stdout).take(512).read_line(&mut line) {
                    Ok(n) if n > 0 && n < 512 && line.ends_with('\n') => {
                        if tx.send(line.trim_end().to_owned()).is_err() {
                            break;
                        }
                    }
                    _ => break,
                }
            }
        });
        Ok(Self {
            child,
            lines,
            run_id: run_id.to_owned(),
            max_bytes,
            drain_timeout: Duration::from_secs(12),
        })
    }

    pub(crate) fn ready(&mut self, timeout: Duration) -> Result<()> {
        let line = self
            .lines
            .recv_timeout(timeout)
            .context("recorder readiness deadline/disconnect")?;
        ensure!(
            line == format!("ZC_RECORDER_READY {}", self.run_id),
            "invalid recorder readiness"
        );
        ensure!(
            self.child.try_wait()?.is_none(),
            "recorder exited before active session"
        );
        Ok(())
    }

    pub(crate) fn request_abort(&mut self) {
        drop(self.child.stdin.take());
    }

    pub(crate) fn poll_exit(&mut self) -> Result<Option<ExitStatus>> {
        Ok(self.child.try_wait()?)
    }

    pub(crate) fn finish(&mut self) -> Result<()> {
        let status = self.wait(self.drain_timeout)?;
        ensure!(status.success(), "recorder control exited: {status}");
        let line = self
            .lines
            .recv_timeout(Duration::from_secs(1))
            .context("missing recorder receipt")?;
        let parts: Vec<_> = line.split_whitespace().collect();
        ensure!(
            parts.len() == 4 && parts[0] == "ZC_RECORDER_FLUSHED" && parts[1] == self.run_id,
            "invalid recorder receipt identity"
        );
        let bytes: u64 = parts[2].parse()?;
        ensure!(
            (1..=self.max_bytes).contains(&bytes)
                && parts[3].len() == 64
                && parts[3]
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "invalid recorder receipt metadata"
        );
        println!("{line}");
        Ok(())
    }

    fn wait(&mut self, timeout: Duration) -> Result<ExitStatus> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.child.try_wait()? {
                return Ok(status);
            }
            ensure!(Instant::now() < deadline, "recorder drain deadline");
            thread::sleep(Duration::from_millis(25));
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        if self.wait(Duration::from_secs(5)).is_err() {
            eprintln!("ZC_RECORDER_CLEANUP_UNCONFIRMED");
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, process::Command};

    #[test]
    fn real_child_exit_requires_matching_receipt() -> Result<()> {
        for (marker, expected) in [
            (
                "ZC_RECORDER_FLUSHED test 42 aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                true,
            ),
            (
                "ZC_RECORDER_FLUSHED stale 42 aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                false,
            ),
            ("", false),
        ] {
            let child = Command::new("bash")
                .args([
                    "-c",
                    "printf 'ZC_RECORDER_READY test\\n'; read -r _; printf '%s\\n' \"$1\"",
                    "--",
                    marker,
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()?;
            let mut recorder = Recorder::from_child(child, "test", 128 * 1024 * 1024)?;
            recorder.ready(Duration::from_secs(2))?;
            recorder
                .child
                .stdin
                .as_mut()
                .unwrap()
                .write_all(b"finish\n")?;
            assert_eq!(recorder.finish().is_ok(), expected);
        }
        Ok(())
    }
}
