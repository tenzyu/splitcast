use std::time::{Duration, Instant};

const NS: u128 = 1_000_000_000;

pub(super) struct Clock {
    hz: u32,
    origin: Option<Instant>,
    next_slot: u128,
    skipped: u128,
    pub(super) requests: u64,
    pub(super) ready: u64,
    pub(super) failed: u64,
}

impl Clock {
    pub(super) fn new(hz: u32) -> Self {
        assert!((1..=240).contains(&hz));
        Self {
            hz,
            origin: None,
            next_slot: 0,
            skipped: 0,
            requests: 0,
            ready: 0,
            failed: 0,
        }
    }

    pub(super) fn wait(&self, now: Instant) -> Duration {
        let Some(origin) = self.origin else {
            return Duration::ZERO;
        };
        let deadline_ns = (self.next_slot * NS).div_ceil(u128::from(self.hz));
        let ns = deadline_ns.saturating_sub(now.saturating_duration_since(origin).as_nanos());
        Duration::new((ns / NS) as u64, (ns % NS) as u32)
    }

    pub(super) fn admit(&mut self, now: Instant) -> bool {
        if !self.wait(now).is_zero() {
            return false;
        }
        let origin = *self.origin.get_or_insert(now);
        let slot = now.saturating_duration_since(origin).as_nanos() * u128::from(self.hz) / NS;
        self.skipped += slot.saturating_sub(self.next_slot);
        self.next_slot = slot + 1;
        true
    }

    pub(super) fn skipped_slots(&self) -> u128 {
        self.skipped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phase_180_seconds() {
        let t = Instant::now();
        let mut c = Clock::new(60);
        for slot in 0..10_800_u64 {
            let offset = (slot * 1_000_000_000).div_ceil(60);
            let now = t + Duration::from_nanos(offset);
            assert!(c.admit(now));
            assert!(!c.admit(now));
        }
        assert_eq!(c.wait(t + Duration::from_secs(180)), Duration::ZERO);
        assert_eq!(c.skipped_slots(), 0);
    }

    #[test]
    fn late_wake_discards_slots() {
        let t = Instant::now();
        let mut c = Clock::new(60);
        assert!(c.admit(t));
        let late = t + Duration::from_millis(500);
        assert!(c.admit(late));
        assert!(!c.admit(late));
        assert_eq!(c.skipped_slots(), 29);
        assert_eq!(c.wait(late), Duration::from_nanos(16_666_667));
    }

    #[test]
    fn no_early_admission() {
        let t = Instant::now();
        let mut c = Clock::new(60);
        assert!(c.admit(t));
        assert!(!c.admit(t + Duration::from_nanos(16_666_666)));
        assert!(c.admit(t + Duration::from_nanos(16_666_667)));
    }
}
