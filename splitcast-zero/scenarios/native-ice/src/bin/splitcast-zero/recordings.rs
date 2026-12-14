//! Receiver-local control only. No borrow of the sender task, game or primary recorder.
use super::{Ordering, STOP};
use anyhow::{Context, Result, ensure};
use splitcast_zero_reactive::{App, State, Status};
use splitcast_zero_transport::components::{LocalReceiver, RecordingSink};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    num::NonZeroU64,
    os::{
        fd::{AsFd, AsRawFd},
        unix::fs::DirBuilderExt,
    },
    path::PathBuf,
    time::Duration,
};

fn report(message: impl std::fmt::Display) -> Result<()> {
    writeln!(io::stdout().lock(), "RECORDING {message}")?;
    Ok(())
}

fn settle(mut step: impl FnMut() -> splitcast_zero_reactive::Result<Status>) -> Result<()> {
    while matches!(step()?, Status::Pending(_)) {
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

pub(super) fn run(id: &str) -> Result<()> {
    let root = PathBuf::from(std::env::var_os("HOME").context("missing HOME")?)
        .join(".local/share/splitcast-zero/runs")
        .join(id);
    let receiver = root.join("receiver");
    let takes = root.join("takes");
    let desired = State::new(None::<NonZeroU64>);
    let mut app = App::new(|s| {
        let input = s.resource::<LocalReceiver>("receiver", receiver.clone(), ())?;
        if let Some(n) = s.read(&desired) {
            s.resource::<RecordingSink<LocalReceiver>>(
                "secondary",
                takes.join(format!("{n}.mkv")),
                input,
            )?;
        }
        Ok(())
    });
    app.flush()?;
    fs::DirBuilder::new().mode(0o700).create(&takes)?;
    let result = (|| -> Result<()> {
        let mut input = File::from(io::stdin().as_fd().try_clone_to_owned()?);
        let mut fd = libc::pollfd {
            fd: input.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let mut line = Vec::new();
        while !STOP.load(Ordering::Relaxed) {
            // SAFETY: one valid pollfd, borrowing the open input above.
            let ready = unsafe { libc::poll(&mut fd, 1, 100) };
            if ready < 0 {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(e.into());
            }
            if let Some(n) = desired.get()
                && app.runtime().fault().is_none()
                && let Err(e) = app.poll()
            {
                eprintln!("{e}");
                report(format_args!("failed={n}"))?;
            }
            if ready == 0 {
                continue;
            }
            let mut byte = [0u8];
            if input.read(&mut byte)? == 0 {
                ensure!(line.is_empty(), "incomplete take");
                break;
            }
            if byte[0] != b'\n' {
                ensure!(line.len() < 20 && byte[0].is_ascii_digit(), "invalid take");
                line.push(byte[0]);
                continue;
            }
            let next = NonZeroU64::new(std::str::from_utf8(&line)?.parse()?);
            line.clear();
            desired.set(next);
            match (next, settle(|| app.flush())) {
                (Some(n), Ok(())) => report(format_args!("active={n}"))?,
                (Some(n), Err(e)) => {
                    eprintln!("{e}");
                    report(format_args!("failed={n}"))?
                }
                (None, result) => {
                    result?;
                    report("idle")?
                }
            }
        }
        ensure!(app.runtime().fault().is_none(), "recording failed");
        Ok(())
    })();
    settle(|| app.shutdown())?;
    result
}
