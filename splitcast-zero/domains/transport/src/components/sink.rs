//! Optional receiver-side recording for isolated sessions. The receiver must
//! offer each subscriber a fresh, independently decodable NUT stream.
use splitcast_zero_reactive::{Access, Error, Health, Ref, Resource, Result, Retirement};
use std::{
    cell::{Cell, RefCell},
    fs::{self, OpenOptions},
    io::{self, Write},
    marker::PhantomData,
    num::NonZeroU16,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

/// No SSH, driver, capture, or receiver shutdown capability is needed.
pub trait RecordingSource: Resource {
    fn recording_port(&self) -> Result<NonZeroU16>;
}

#[derive(Clone, Copy)]
enum Phase {
    Recording,
    Draining(Instant),
    Aborting,
    Reaped,
}

/// Props select a fresh output in a private, caller-owned directory. A
/// successful muxer exit publishes the file, without certifying A/V quality.
pub struct RecordingSink<S> {
    child: RefCell<Child>,
    phase: Cell<Phase>,
    staging: PathBuf,
    source: PhantomData<fn() -> S>,
}

impl<S> RecordingSink<S> {
    fn start(port: NonZeroU16, destination: &Path) -> io::Result<Self> {
        if destination.try_exists()? {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let staging = destination.with_added_extension("part");
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&staging)?;
        // Reserve stdin for FFmpeg's quit command. A byte-level EOF can
        // silently publish half a PCM or H.264 packet even with -xerror.
        // Only the typed loopback port contributes to the input URL.
        let child = Command::new("ffmpeg")
            .args([
                "-stdin",
                "-v",
                "error",
                "-xerror",
                "-protocol_whitelist",
                "tcp",
                "-probesize",
                "32",
                "-abort_on",
                "empty_output+empty_output_stream",
                "-f",
                "nut",
                "-i",
                &format!("tcp://127.0.0.1:{port}"),
                "-map",
                "0:v:0",
                "-map",
                "0:a:0",
                "-c",
                "copy",
                "-t",
                "3600",
                "-fs",
                "13958643712",
                "-f",
                "matroska",
                "-cluster_time_limit",
                "250",
                "-flush_packets",
                "1",
                "pipe:1",
            ])
            .stdin(Stdio::piped())
            .stdout(file)
            .spawn()
            .inspect_err(|_| discard(&staging))?;
        Ok(Self {
            child: RefCell::new(child),
            phase: Cell::new(Phase::Recording),
            staging,
            source: PhantomData,
        })
    }
}

fn discard(staging: &Path) {
    if let Err(e) = fs::remove_file(staging) {
        eprintln!("recording staging cleanup failed: {e}");
    }
}

impl<S: RecordingSource> Resource for RecordingSink<S> {
    type Props = PathBuf;
    type Inputs = Ref<S>;

    fn mount(path: &PathBuf, source: &Ref<S>, a: &Access<'_>) -> Result<Self> {
        Self::start(a.get(source)?.recording_port()?, path)
            .map_err(|e| Error::rejected(format!("recording start: {e}")))
    }

    fn observe(&self, _: &PathBuf, _: &Ref<S>, _: &Access<'_>) -> Result<Health> {
        if let Some(status) = self.child.borrow_mut().try_wait()? {
            self.phase.set(Phase::Reaped);
            return Err(Error::new(format!("recording exited early: {status}")));
        }
        Ok(Health::Current)
    }

    fn retire(&mut self, path: &PathBuf, _: &Ref<S>, _: &Access<'_>) -> Result<Retirement> {
        if matches!(self.phase.get(), Phase::Reaped) {
            // An earlier failed recording still has certified process exit.
            return Ok(Retirement::Ready);
        }
        if matches!(self.phase.get(), Phase::Recording) {
            if let Some(status) = self.child.get_mut().try_wait()? {
                self.phase.set(Phase::Reaped);
                return Err(Error::new(format!("recording exited early: {status}")));
            }
            // FFmpeg stops scheduling complete packets and writes its own
            // trailer. A stalled input may never service q. Never publish
            // after a failed command or an expired deadline.
            let child = self.child.get_mut();
            self.phase.set(Phase::Aborting);
            if child
                .stdin
                .take()
                .is_some_and(|mut control| control.write_all(b"q").is_ok())
            {
                self.phase
                    .set(Phase::Draining(Instant::now() + Duration::from_secs(5)));
            }
        }
        let Some(status) = self.child.get_mut().try_wait()? else {
            if matches!(self.phase.get(), Phase::Draining(deadline) if Instant::now() >= deadline) {
                self.phase.set(Phase::Aborting);
            }
            if matches!(self.phase.get(), Phase::Aborting) {
                self.child.get_mut().kill()?;
            }
            return Ok(Retirement::Pending);
        };
        let drained = matches!(self.phase.replace(Phase::Reaped), Phase::Draining(_));
        if !drained || !status.success() || self.staging.metadata()?.len() == 0 {
            return Err(Error::new(format!("recording failed: {status}")));
        }
        // Atomic publication, including if another writer won the race.
        fs::hard_link(&self.staging, path)?;
        Ok(Retirement::Ready)
    }
}

impl<S> Drop for RecordingSink<S> {
    fn drop(&mut self) {
        if !matches!(self.phase.get(), Phase::Reaped)
            && let Err(e) = self
                .child
                .get_mut()
                .kill()
                .and_then(|_| self.child.get_mut().wait())
        {
            eprintln!("recording cleanup unconfirmed: {e}");
        }
        discard(&self.staging);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use splitcast_zero_reactive::{App, State, Status};
    use std::{
        net::{Ipv4Addr, Shutdown, TcpListener, TcpStream},
        thread,
    };

    struct Endpoint(NonZeroU16);
    impl Resource for Endpoint {
        type Props = NonZeroU16;
        type Inputs = ();
        fn mount(port: &NonZeroU16, _: &(), _: &Access<'_>) -> Result<Self> {
            Ok(Self(*port))
        }
        fn retire(&mut self, _: &NonZeroU16, _: &(), _: &Access<'_>) -> Result<Retirement> {
            Ok(Retirement::Ready)
        }
    }
    impl RecordingSource for Endpoint {
        fn recording_port(&self) -> Result<NonZeroU16> {
            Ok(self.0)
        }
    }

    struct Directory(PathBuf);
    impl Directory {
        fn new() -> io::Result<Self> {
            let name = format!("secondary-recording-{:x}", getrandom::u64().unwrap());
            let path = std::env::temp_dir().join(name);
            fs::create_dir(&path)?;
            Ok(Self(path))
        }
    }
    impl Drop for Directory {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn recording_collision_is_local_and_preserves_contents() -> Result<()> {
        let dir = Directory::new()?;
        let path = dir.0.join("existing.mkv");
        fs::write(&path, b"previous")?;
        let enabled = State::new(false);
        let mut app = App::new(|s| {
            let source = s.resource::<Endpoint>("receiver", NonZeroU16::MIN, ())?;
            if s.read(&enabled) {
                s.resource::<RecordingSink<Endpoint>>("sink", path.clone(), source.clone())?;
            }
            Ok(source)
        });
        app.flush()?;
        let source = app.output().unwrap().clone();
        let before = app.runtime().stamp(&source)?;
        assert!(app.set(&enabled, true).is_err());
        assert_eq!(app.runtime().stamp(&source)?, before);
        assert_eq!(fs::read(&path)?, b"previous");
        assert_eq!(app.set(&enabled, false)?, Status::Stable);
        assert_eq!(app.shutdown()?, Status::Stable);
        Ok(())
    }

    fn accept(listener: &TcpListener) -> io::Result<TcpStream> {
        let deadline = Instant::now() + Duration::from_secs(5);
        listener.set_nonblocking(true)?;
        loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    stream.set_nonblocking(false)?;
                    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
                    return Ok(stream);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(e) => return Err(e),
            }
        }
    }

    enum Input {
        Live,
        Malformed,
        EarlyEof,
    }

    #[test]
    #[ignore = "requires isolated TCP loopback and FFmpeg"]
    fn secondary_recording_loopback() -> Result<()> {
        exercise(Input::Live)
    }

    #[test]
    #[ignore = "requires isolated TCP loopback and FFmpeg"]
    fn secondary_recording_loopback_isolates_early_exit() -> Result<()> {
        exercise(Input::Malformed)?;
        exercise(Input::EarlyEof)
    }

    #[test]
    #[ignore = "requires isolated TCP loopback and FFmpeg"]
    fn secondary_recording_loopback_stalled_input_never_publishes() -> Result<()> {
        let dir = Directory::new()?;
        let path = dir.0.join("stalled.mkv");
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = NonZeroU16::new(listener.local_addr()?.port()).unwrap();
        let mut app = App::new(|s| {
            let source = s.resource::<Endpoint>("receiver", port, ())?;
            s.resource::<RecordingSink<Endpoint>>("sink", path.clone(), source)
        });
        assert_eq!(app.flush()?, Status::Stable);
        let _stalled = accept(&listener)?;
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match app.shutdown() {
                Ok(Status::Pending(_)) => assert!(Instant::now() < deadline),
                Ok(Status::Stable) => panic!("accepted stalled recording"),
                Err(e) => {
                    assert!(e.to_string().contains("recording failed"), "{e}");
                    break;
                }
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(app.shutdown()?, Status::Stable);
        assert!(app.runtime().retirement_certified());
        assert!(!path.exists());
        assert!(!path.with_added_extension("part").exists());
        Ok(())
    }

    fn feed_until_detached(
        socket: &mut TcpStream,
        tail: &[u8],
        mut drive: impl FnMut() -> Result<Status>,
    ) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut chunks = tail.chunks(5000);
        while matches!(drive()?, Status::Pending(_)) {
            assert!(Instant::now() < deadline);
            if let Some(chunk) = chunks.next() {
                match socket.write_all(chunk) {
                    Ok(()) => {}
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset
                        ) => {}
                    Err(e) => return Err(e.into()),
                }
            }
            thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }

    // TCP write completion does not imply that FFmpeg has consumed even
    // one packet. Require independent evidence of both tracks in staging
    // before testing a successful live cut, including on slower muxers.
    fn await_media(path: &Path) -> io::Result<()> {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            let packets = Command::new("ffprobe")
                .args([
                    "-v",
                    "error",
                    "-show_entries",
                    "packet=stream_index",
                    "-of",
                    "csv=p=0",
                ])
                .arg(path.with_added_extension("part"))
                .output()?;
            let mut lines = packets.stdout.split(|b| *b == b'\n');
            if lines.clone().any(|s| s == b"0") && lines.any(|s| s == b"1") {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(20));
        }
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "missing staged A/V packets",
        ))
    }

    fn exercise(input: Input) -> Result<()> {
        let dir = Directory::new()?;
        let main = dir.0.join("main.mkv");
        let extra = dir.0.join("secondary.mkv");
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = NonZeroU16::new(listener.local_addr()?.port()).unwrap();
        let fixture = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=64x64:rate=10",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000",
                "-t",
                "12",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-tune",
                "zerolatency",
                "-c:a",
                "pcm_s16le",
                "-f",
                "nut",
                "pipe:1",
            ])
            .output()?;
        assert!(fixture.status.success());
        let enabled = State::new(false);
        let mut app = App::new(|s| {
            let source = s.resource::<Endpoint>("receiver", port, ())?;
            let primary =
                s.resource::<RecordingSink<Endpoint>>("main", main.clone(), source.clone())?;
            if s.read(&enabled) {
                s.resource::<RecordingSink<Endpoint>>("optional", extra.clone(), source)?;
            }
            Ok(primary)
        });
        assert_eq!(app.flush()?, Status::Stable);
        let primary = app.output().unwrap().clone();
        let before = app.runtime().stamp(&primary)?;
        let mut first = accept(&listener)?;
        // FFmpeg 7.1.6 emits a 2048-byte PCM packet at byte 117206.
        // Simulated EOF after 277 bytes muxed successfully but failed
        // decode. Keep both subscriptions live across that cut.
        let (prefix, tail) = fixture.stdout.split_at(117_483);
        first.write_all(prefix)?;
        assert_eq!(app.set(&enabled, true)?, Status::Stable);
        let mut second = accept(&listener)?;
        let deadline = Instant::now() + Duration::from_secs(10);
        if matches!(input, Input::Malformed) {
            second.write_all(b"not a NUT stream")?;
        } else {
            second.write_all(prefix)?;
        }
        if matches!(input, Input::Live) {
            await_media(&extra)?;
            enabled.set(false);
            feed_until_detached(&mut second, tail, || app.flush())?;
            assert!(extra.exists());
        } else {
            second.shutdown(Shutdown::Write)?;
            let error = loop {
                if let Err(e) = app.poll() {
                    break e;
                }
                assert!(Instant::now() < deadline);
                thread::sleep(Duration::from_millis(10));
            };
            assert!(
                error.to_string().contains("recording exited early"),
                "{error}"
            );
            assert!(app.runtime().fault_at(&primary).is_none());
        }
        assert_eq!(app.runtime().stamp(&primary)?, before);
        assert!(!main.exists());
        // Finish the primary after detaching or failing the other subscriber.
        await_media(&main)?;
        first.write_all(&tail[..8192])?;
        feed_until_detached(&mut first, &tail[8192..], || app.shutdown())?;
        assert!(app.runtime().retirement_certified());
        assert!(main.exists());
        assert_eq!(extra.exists(), matches!(input, Input::Live));
        assert!(!extra.with_added_extension("part").exists());
        for path in [&main, &extra].into_iter().filter(|p| p.exists()) {
            assert!(!path.with_added_extension("part").exists());
            assert!(
                Command::new("ffmpeg")
                    .args(["-v", "error", "-xerror", "-i"])
                    .arg(path)
                    .args(["-map", "0:v:0", "-map", "0:a:0", "-f", "null", "-"])
                    .status()?
                    .success()
            );
        }
        Ok(())
    }
}
