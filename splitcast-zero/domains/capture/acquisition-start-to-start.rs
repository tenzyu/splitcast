use std::time::{Duration, Instant};

pub(super) struct Clock {
    interval: Duration,
    last_start: Option<Instant>,
    pub(super) requests: u64,
    pub(super) ready: u64,
    pub(super) failed: u64,
}

impl Clock {
    pub(super) fn new(hz: u32) -> Self {
        assert!((1..=240).contains(&hz));
        Self {
            interval: Duration::from_nanos(1_000_000_000_u64.div_ceil(u64::from(hz))),
            last_start: None,
            requests: 0,
            ready: 0,
            failed: 0,
        }
    }

    pub(super) fn wait(&self, now: Instant) -> Duration {
        self.last_start.map_or(Duration::ZERO, |start| {
            self.interval
                .saturating_sub(now.saturating_duration_since(start))
        })
    }

    pub(super) fn admit(&mut self, now: Instant) -> bool {
        if !self.wait(now).is_zero() {
            return false;
        }
        self.last_start = Some(now);
        true
    }

    pub(super) fn skipped_slots(&self) -> u128 {
        // The shared diagnostic summary has this field; B has no slot lattice.
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimum_interval_and_no_duplicate_admission() {
        let t = Instant::now();
        let mut clock = Clock::new(60);
        assert!(clock.admit(t));
        assert!(!clock.admit(t));
        assert!(!clock.admit(t + Duration::from_nanos(16_666_666)));
        assert!(clock.admit(t + Duration::from_nanos(16_666_667)));
    }

    #[test]
    fn short_service_waits_only_remaining_interval() {
        let t = Instant::now();
        let mut clock = Clock::new(60);
        assert!(clock.admit(t));
        let complete = t + Duration::from_millis(8);
        assert_eq!(clock.wait(complete), Duration::from_nanos(8_666_667));
        assert!(!clock.admit(complete));
    }

    #[test]
    fn late_completion_has_no_catchup_debt() {
        let t = Instant::now();
        let mut clock = Clock::new(60);
        assert!(clock.admit(t));
        let late = t + Duration::from_millis(500);
        assert!(clock.admit(late));
        assert!(!clock.admit(late));
        assert_eq!(clock.wait(late), Duration::from_nanos(16_666_667));
        assert_eq!(clock.skipped_slots(), 0);
    }

    #[test]
    fn admission_starts_are_bounded_under_jitter() {
        let t = Instant::now();
        let mut clock = Clock::new(60);
        let mut previous = None;
        for ms in 0..180_000_u64 {
            let now = t + Duration::from_millis(ms);
            if clock.admit(now) {
                if let Some(start) = previous {
                    assert!(now.duration_since(start) >= Duration::from_nanos(16_666_667));
                }
                previous = Some(now);
                assert!(!clock.admit(now));
            }
        }
    }

    #[test]
    fn counters_initially_empty() {
        let clock = Clock::new(60);
        assert_eq!((clock.requests, clock.ready, clock.failed), (0, 0, 0));
    }
}
