use serde_json::{Value, json};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReason {
    DurationElapsed,
    OperatorRequested,
    StartupFailed,
    ActiveFailed,
    DrainFailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Startup,
    Active { deadline: Instant },
    StopRequested,
    Draining,
    Cleanup,
    Terminal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Proof {
    Unknown,
    Verified,
    Failed,
    NotApplicable,
}

/// These fields describe distinct authorities. A process exit is not a
/// receiver playout receipt, and sender retirement is not GPU pool release.
pub struct Completion {
    pub source_sealed: Proof,
    pub audio_capture: Proof,
    pub sender_end: Proof,
    pub gpu_pool: Proof,
    pub receiver_exit: Proof,
    pub receiver_playout: Proof,
    pub recorder_flush: Proof,
    pub observer: Proof,
    pub authorization_released: Proof,
    pub recording_verified: Proof,
    pub production_flush: Proof,
    pub production_verified: Proof,
}

impl Completion {
    fn new(remote: bool, production: bool) -> Self {
        Self {
            source_sealed: Proof::Unknown, audio_capture: Proof::Unknown, sender_end: Proof::Unknown,
            gpu_pool: Proof::Unknown, receiver_exit: Proof::Unknown,
            receiver_playout: Proof::Unknown,
            recorder_flush: if remote { Proof::Unknown } else { Proof::NotApplicable },
            observer: Proof::Unknown,
            authorization_released: Proof::Unknown,
            recording_verified: if remote { Proof::Unknown } else { Proof::NotApplicable },
            production_flush: if production { Proof::Unknown } else { Proof::NotApplicable },
            production_verified: if production { Proof::Unknown } else { Proof::NotApplicable },
        }
    }

    fn complete(&self) -> bool {
        [self.source_sealed, self.audio_capture, self.sender_end, self.gpu_pool, self.receiver_exit,
            self.receiver_playout, self.recorder_flush, self.observer, self.authorization_released, self.recording_verified, self.production_flush, self.production_verified].into_iter()
            .all(|p| matches!(p, Proof::Verified | Proof::NotApplicable))
    }
}

pub struct Session {
    phase: Phase,
    stop: Option<StopReason>,
    pub completion: Completion,
    pub audio: Option<crate::AudioSummary>,
}

impl Session {
    pub fn new(remote: bool, production: bool) -> Self {
        Self { phase: Phase::Startup, stop: None, completion: Completion::new(remote, production), audio: None }
    }

    pub fn note_operator_stop(&mut self) {
        if self.phase == Phase::Startup { self.stop.get_or_insert(StopReason::OperatorRequested); }
    }

    pub fn cancel_startup(&mut self) {
        assert_eq!(self.phase, Phase::Startup);
        self.stop.get_or_insert(StopReason::OperatorRequested);
    }

    pub fn ready(&mut self, now: Instant, duration: Duration) {
        assert_eq!(self.phase, Phase::Startup);
        self.phase = Phase::Active { deadline: now + duration };
    }

    pub fn poll(&mut self, now: Instant, operator_requested: bool) -> Option<StopReason> {
        if let Phase::Active { deadline } = self.phase {
            self.stop = if operator_requested { Some(StopReason::OperatorRequested) }
                else if now >= deadline { Some(StopReason::DurationElapsed) }
                else { None };
            if self.stop.is_some() { self.phase = Phase::StopRequested; }
        }
        self.stop
    }

    pub fn drain(&mut self) {
        assert_eq!(self.phase, Phase::StopRequested);
        // Caller has exited acquisition loop; not proof of capture epoch
        // revocation or release of an outstanding GPU read.
        self.completion.source_sealed = Proof::Verified;
        self.phase = Phase::Draining;
    }

    pub fn cleanup(&mut self, media_ok: bool) {
        if !media_ok {
            let reason = match self.phase {
                Phase::Startup => StopReason::StartupFailed,
                Phase::Active { .. } => StopReason::ActiveFailed,
                _ => StopReason::DrainFailed,
            };
            self.stop.get_or_insert(reason);
        }
        self.phase = Phase::Cleanup;
    }

    pub fn terminal(&mut self, observer_ok: bool, media_ok: bool, run_id: &str) -> Value {
        assert_eq!(self.phase, Phase::Cleanup);
        self.completion.observer = if observer_ok { Proof::Verified } else { Proof::Failed };
        self.phase = Phase::Terminal;
        let c = &self.completion;
        json!({
            "schema": 1, "scope": "session-status", "run_id": run_id,
            "phase": "terminal", "stop_reason": self.stop.map(|r| format!("{r:?}")),
            "diagnostic_pass": media_ok && observer_ok,
            "completion_verified": media_ok && c.complete(),
            "physical_acceptance": "unverified",
            "game_audio_source": self.audio.as_ref().map(|a| json!({
                "frames": a.frames, "nonzero_frames": a.nonzero_frames,
                "channels": 2, "sample_rate": 48000, "clock_observation": "CallbackArrival",
            })),
            "obligations": {
                "acquisition_sealed": format!("{:?}", c.source_sealed),
                "audio_capture": format!("{:?}", c.audio_capture),
                "sender_end": format!("{:?}", c.sender_end),
                "gpu_pool": format!("{:?}", c.gpu_pool),
                "receiver_exit": format!("{:?}", c.receiver_exit),
                "receiver_playout": format!("{:?}", c.receiver_playout),
                "recorder_flush": format!("{:?}", c.recorder_flush),
                "observer": format!("{:?}", c.observer),
                "authorization_released": format!("{:?}", c.authorization_released),
                "recording_verified": format!("{:?}", c.recording_verified),
                "production_flush": format!("{:?}", c.production_flush),
                "production_verified": format!("{:?}", c.production_verified),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_deadline_is_relative_to_readiness_and_stop_is_sticky() {
        let start = Instant::now();
        let mut session = Session::new(true, false);
        session.ready(start, Duration::from_secs(180));
        assert_eq!(session.poll(start + Duration::from_secs(179), false), None);
        assert_eq!(session.poll(start + Duration::from_secs(180), false), Some(StopReason::DurationElapsed));
        assert_eq!(session.poll(start, true), Some(StopReason::DurationElapsed));
        session.drain();
        assert_eq!(session.completion.source_sealed, Proof::Verified);
    }

    #[test]
    fn operator_stop_does_not_imply_other_obligations() {
        let now = Instant::now();
        let mut session = Session::new(true, false);
        session.ready(now, Duration::from_secs(180));
        assert_eq!(session.poll(now, true), Some(StopReason::OperatorRequested));
        session.drain();
        session.completion.sender_end = Proof::Verified;
        session.completion.gpu_pool = Proof::Verified;
        session.completion.receiver_exit = Proof::Verified;
        session.cleanup(true);
        let report = session.terminal(true, true, "test");
        assert_eq!(report["diagnostic_pass"], true);
        assert_eq!(report["completion_verified"], false);
        assert_eq!(report["obligations"]["receiver_playout"], "Unknown");
        assert_eq!(report["obligations"]["recorder_flush"], "Unknown");
    }

    #[test]
    fn startup_and_drain_failures_remain_incomplete() {
        let mut startup = Session::new(true, false);
        startup.cleanup(false);
        let report = startup.terminal(false, false, "test");
        assert_eq!(report["stop_reason"], "StartupFailed");
        assert_eq!(report["completion_verified"], false);
        let now = Instant::now();
        let mut drain = Session::new(true, false);
        drain.ready(now, Duration::ZERO);
        drain.poll(now, false);
        drain.drain();
        drain.completion.sender_end = Proof::Failed;
        drain.cleanup(false);
        let report = drain.terminal(false, false, "test");
        assert_eq!(report["stop_reason"], "DurationElapsed");
        assert_eq!(report["diagnostic_pass"], false);
        assert_eq!(report["obligations"]["gpu_pool"], "Unknown");
    }
}

/// The outer error retains the native obligation for an explicit retry.
/// Once joined, even a panic is a terminal workload failure, not a live worker.
pub fn join_until<T>(
    worker: &mut Option<std::thread::JoinHandle<anyhow::Result<T>>>,
    deadline: Instant,
) -> crate::HostResult<anyhow::Result<T>> {
    let handle = worker.as_ref().ok_or_else(|| crate::host_error("worker already joined"))?;
    while !handle.is_finished() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(crate::host_error("worker exit unconfirmed at deadline"));
        }
        std::thread::sleep(remaining.min(Duration::from_millis(1)));
    }
    let handle = worker.take().expect("exclusive owner checked above");
    Ok(handle.join().unwrap_or_else(|_| Err(anyhow::anyhow!("worker panicked"))))
}

#[test]
fn deadline_retains_worker_and_panic_is_terminal() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut worker = Some(std::thread::spawn(move || -> anyhow::Result<()> {
        rx.recv()?;
        panic!("injected");
    }));
    assert!(join_until(&mut worker, Instant::now()).is_err());
    assert!(worker.is_some());
    tx.send(()).unwrap();
    let result = join_until(&mut worker, Instant::now() + Duration::from_secs(2)).unwrap();
    assert!(result.is_err());
    assert!(worker.is_none());
    assert!(join_until(&mut worker, Instant::now()).is_err());
}
