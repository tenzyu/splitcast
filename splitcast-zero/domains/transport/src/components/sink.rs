//! Optional receiver-side recording for isolated sessions. The receiver must
//! offer each subscriber a fresh, independently decodable NUT stream.
use splitcast_zero_reactive::{Access, Error, Health, Ref, Resource, Result, Retirement};
use std::{
    cell::{Cell, RefCell},
    fs::{self, OpenOptions},
    io,
    marker::PhantomData,
    net::{Ipv4Addr, Shutdown, TcpStream},
    num::NonZeroU16,
    os::{fd::OwnedFd, unix::fs::OpenOptionsExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

/// No SSH, driver, capture, or receiver shutdown capability is needed.
pub trait RecordingSource: Resource {
    fn recording_port(&self) -> NonZeroU16;
}

#[derive(Clone, Copy)]
enum Phase {
    Recording,
    Draining(Instant),
    Reaped,
}

/// Props select a fresh output in a private, caller-owned directory. A
/// successful muxer exit publishes the file, without certifying A/V quality.
pub struct RecordingSink<S> {
    socket: TcpStream,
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
        let socket = TcpStream::connect_timeout(
            &(Ipv4Addr::LOCALHOST, port.get()).into(),
            Duration::from_secs(1),
        )?;
        let input = OwnedFd::from(socket.try_clone()?);
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&staging)?;
        // A connected descriptor limits the demuxer to this subscription.
        // Control-plane reconciliation never handles individual packets.
        let child = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-v",
                "error",
                "-xerror",
                "-protocol_whitelist",
                "pipe",
                "-f",
                "nut",
                "-i",
                "pipe:0",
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
                "pipe:1",
            ])
            .stdin(Stdio::from(input))
            .stdout(file)
            .spawn()
            .inspect_err(|_| discard(&staging))?;
        Ok(Self {
            socket,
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
        Self::start(a.get(source)?.recording_port(), path)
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
            // Signal EOF only to this subscriber. The source and all other
            // subscriptions remain live while FFmpeg writes the trailer.
            match self.socket.shutdown(Shutdown::Read) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotConnected => {}
                Err(e) => return Err(e.into()),
            }
            self.phase
                .set(Phase::Draining(Instant::now() + Duration::from_secs(5)));
        }
        let Some(status) = self.child.get_mut().try_wait()? else {
            if matches!(self.phase.get(), Phase::Draining(deadline) if Instant::now() >= deadline) {
                self.child.get_mut().kill()?;
            }
            return Ok(Retirement::Pending);
        };
        self.phase.set(Phase::Reaped);
        if !status.success() || self.staging.metadata()?.len() == 0 {
            return Err(Error::new(format!("recording failed: {status}")));
        }
        // Atomic publication, including if another writer won the race.
        fs::hard_link(&self.staging, path)?;
        Ok(Retirement::Ready)
    }
}

impl<S> Drop for RecordingSink<S> {
    fn drop(&mut self) {
        if !matches!(self.phase.get(), Phase::Reaped) {
            if let Err(e) = self
                .child
                .get_mut()
                .kill()
                .and_then(|_| self.child.get_mut().wait())
            {
                eprintln!("recording cleanup unconfirmed: {e}");
            }
        }
        discard(&self.staging);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use splitcast_zero_reactive::{App, State, Status};
    use std::{io::Write, net::TcpListener, thread};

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
        fn recording_port(&self) -> NonZeroU16 {
            self.0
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
                "1",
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
        let half = fixture.stdout.len() / 2;
        first.write_all(&fixture.stdout[..half])?;
        assert_eq!(app.set(&enabled, true)?, Status::Stable);
        let mut second = accept(&listener)?;
        let deadline = Instant::now() + Duration::from_secs(10);
        if matches!(input, Input::Malformed) {
            second.write_all(b"not a NUT stream")?;
        } else {
            second.write_all(&fixture.stdout)?;
        }
        if matches!(input, Input::Live) {
            enabled.set(false);
            while matches!(app.flush()?, Status::Pending(_)) {
                assert!(Instant::now() < deadline);
                thread::sleep(Duration::from_millis(10));
            }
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
        first.write_all(&fixture.stdout[half..])?;
        while matches!(app.shutdown()?, Status::Pending(_)) {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(10));
        }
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
