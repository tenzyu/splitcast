//! Supervision of a distinct receiver-local OBS consumer. Failure is recorded
//! without interrupting raw media acquisition.
use anyhow::{Context, Result, ensure};
use splitcast_zero_transport::SshPeer;
use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Child, ExitStatus, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProductionBackend {
    Software,
    Gpu,
}

impl ProductionBackend {
    fn name(self) -> &'static str {
        match self {
            Self::Software => "software",
            Self::Gpu => "gpu",
        }
    }
}

const EXECUTABLE: &str =
    "\"$HOME/.local/share/splitcast-zero/production/bin/splitcast-zero-production\"";

fn display_prefix(backend: ProductionBackend) -> Result<String> {
    if backend == ProductionBackend::Software {
        return Ok(String::new());
    }
    // An existing authorized display is a prerequisite, not something this
    // session creates or reconfigures. Never forward the capture host display.
    let display = std::env::var("ZC_PRODUCTION_DISPLAY")
        .context("GPU backend requires ZC_PRODUCTION_DISPLAY on the receiver")?;
    ensure!(
        display.strip_prefix(':').is_some_and(|n| !n.is_empty()
            && n.len() <= 5
            && n.bytes().all(|b| b.is_ascii_digit())),
        "expected a receiver-local X11 display :N"
    );
    let authority = std::env::var("ZC_PRODUCTION_XAUTHORITY").unwrap_or_default();
    ensure!(
        authority.is_empty()
            || (std::path::Path::new(&authority).is_absolute()
                && !authority.contains(['\n', '\r'])),
        "invalid receiver XAUTHORITY"
    );
    let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    Ok(format!(
        "DISPLAY={} {} ",
        quote(&display),
        if authority.is_empty() {
            String::new()
        } else {
            format!("XAUTHORITY={}", quote(&authority))
        }
    ))
}

#[derive(Clone)]
pub(crate) struct ProductionConfig {
    prefix: String,
    backend: ProductionBackend,
}

impl ProductionConfig {
    pub(crate) fn resolve(ssh: &SshPeer, backend: ProductionBackend, seconds: u64) -> Result<Self> {
        let prefix = display_prefix(backend)?;
        let _ = seconds; // all profiles require the same reconciled receiver
        let contracts = r#"test "$contract" = splitcast-zero-obs-production-v3"#;
        let script = format!(
            "test -x {EXECUTABLE} && contract=$({EXECUTABLE} --contract) && ({contracts}) || {{ echo 'Missing or incompatible receiver package: build .#zero-production into ~/.local/share/splitcast-zero/production' >&2; exit 1; }}"
        );
        let mut child = splitcast_zero_transport::components::ssh::command(ssh, &script)
            .stdin(Stdio::null())
            .spawn()?;
        if let Err(error) = wait(&mut child, Duration::from_secs(15)) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error).context("OBS package preflight");
        }
        Ok(Self { prefix, backend })
    }
}

pub(crate) struct Production {
    child: Child,
    lines: Receiver<String>,
    run_id: String,
    ready: bool,
    max_bytes: u64,
    finish_timeout: Duration,
}

impl Production {
    pub(crate) fn start(
        ssh: &SshPeer,
        config: ProductionConfig,
        run_id: &str,
        seconds: u64,
    ) -> Result<Self> {
        let script = format!(
            "exec env {} {EXECUTABLE} {run_id} {seconds} {}",
            config.prefix,
            config.backend.name()
        );
        let child = splitcast_zero_transport::components::ssh::command(ssh, &script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .context("launch isolated OBS consumer")?;
        let mut host = Self::from_child(child, run_id)?;
        let scale = seconds.div_ceil(600);
        host.max_bytes = 1536 * 1024 * 1024 * scale;
        host.finish_timeout = Duration::from_secs(220 * scale);
        Ok(host)
    }

    fn from_child(mut child: Child, run_id: &str) -> Result<Self> {
        let stdout = child.stdout.take().context("missing OBS control stdout")?;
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
            ready: false,
            max_bytes: 1536 * 1024 * 1024,
            finish_timeout: Duration::from_secs(220),
        })
    }

    fn observe_ready(&mut self) -> Result<()> {
        if !self.ready {
            match self.lines.try_recv() {
                Ok(line) => {
                    ensure!(
                        line == format!("ZC_PRODUCTION_READY {}", self.run_id),
                        "invalid OBS readiness"
                    );
                    println!("{line}");
                    self.ready = true;
                }
                Err(mpsc::TryRecvError::Empty) => (),
                Err(mpsc::TryRecvError::Disconnected) => {
                    anyhow::bail!("OBS control disconnected before ready")
                }
            }
        }
        Ok(())
    }

    pub(crate) fn poll(&mut self) -> Result<()> {
        self.observe_ready()?;
        ensure!(
            self.child.try_wait()?.is_none(),
            "OBS consumer exited early"
        );
        Ok(())
    }

    pub(crate) fn request_abort(&mut self) {
        drop(self.child.stdin.take());
    }

    pub(crate) fn finish(&mut self) -> Result<()> {
        self.observe_ready()?;
        ensure!(
            self.ready,
            "OBS consumer did not start recording before source seal"
        );
        self.child
            .stdin
            .as_mut()
            .context("missing OBS control")?
            .write_all(b"STOP\n")?;
        // Keep the control pipe open until the receipt. The remote decoder and
        // hash run on the production host, not on the capture host.
        wait(&mut self.child, self.finish_timeout)?;
        let line = self
            .lines
            .recv_timeout(Duration::from_secs(1))
            .context("missing OBS recording receipt")?;
        let fields: Vec<_> = line.split_whitespace().collect();
        ensure!(
            fields.len() == 4 && fields[0] == "ZC_PRODUCTION_FLUSHED" && fields[1] == self.run_id,
            "invalid OBS receipt identity"
        );
        let bytes: u64 = fields[2].parse()?;
        ensure!(
            (1..=self.max_bytes).contains(&bytes)
                && fields[3].len() == 64
                && fields[3]
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "invalid OBS receipt metadata"
        );
        println!("{line}");
        Ok(())
    }
}

fn wait(child: &mut Child, timeout: Duration) -> Result<ExitStatus> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), "OBS control process failed: {status}");
            return Ok(status);
        }
        if Instant::now() >= deadline {
            anyhow::bail!("OBS control process deadline");
        }
        thread::sleep(Duration::from_millis(50));
    }
}

impl Drop for Production {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        // The remote process owns its children and sees control EOF. Kill only
        // our SSH child if the remote cleanup cannot be confirmed.
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if self.child.try_wait().ok().flatten().is_some() {
                return;
            }
            if Instant::now() >= deadline {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        eprintln!("ZC_PRODUCTION_CLEANUP_UNCONFIRMED");
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn production_control_requires_matching_ready_and_receipt() -> Result<()> {
    for (id, expected) in [("run", true), ("stale", false)] {
        let child = std::process::Command::new("bash").args(["-c",
            "echo ZC_PRODUCTION_READY run; read -r command; test \"$command\" = STOP; printf 'ZC_PRODUCTION_FLUSHED %s 42 aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\\n' \"$1\"",
            "--", id]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
        let mut p = Production::from_child(child, "run")?;
        let deadline = Instant::now() + Duration::from_secs(2);
        while !p.ready && Instant::now() < deadline {
            p.poll()?;
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(p.finish().is_ok(), expected);
    }
    Ok(())
}
