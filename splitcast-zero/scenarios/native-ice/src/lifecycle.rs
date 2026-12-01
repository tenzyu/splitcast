use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StopReason {
    DurationElapsed,
}

pub(crate) struct ActiveSession {
    deadline: Instant,
    stop: Option<StopReason>,
}

impl ActiveSession {
    pub(crate) fn new(start: Instant, duration: Duration) -> Self {
        Self { deadline: start + duration, stop: None }
    }

    pub(crate) fn poll(&mut self, now: Instant) -> Option<StopReason> {
        if now >= self.deadline {
            self.stop.get_or_insert(StopReason::DurationElapsed);
        }
        self.stop
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_deadline_is_relative_to_readiness_and_stop_is_sticky() {
        let start = Instant::now();
        let mut session = ActiveSession::new(start, Duration::from_secs(180));
        assert_eq!(session.poll(start + Duration::from_secs(179)), None);
        assert_eq!(session.poll(start + Duration::from_secs(180)), Some(StopReason::DurationElapsed));
        assert_eq!(session.poll(start), Some(StopReason::DurationElapsed));
    }
}
