//! Immutable configuration. No native handles or mutable lifecycle state.
use anyhow::{Result, ensure};
use splitcast_zero_obs_production::ProductionBackend;
pub use splitcast_zero_capture_control::Stop;
pub use splitcast_zero_transport::components::Mode;
pub use splitcast_zero_evidence::{Profile, MAX_SECONDS, MAX_PRODUCT_SECONDS};
use splitcast_zero_flestr::components::RATE;

/// Finite, explicitly requested isolation horizon. The media scheduler does
/// not use this value. It sizes evidence and remote child lifetime only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Budget {
    pub profile: Profile,
    pub seconds: u64,
    pub journal_records: u64,
    pub recording_bytes: u64,
}
impl Budget {
    #[cfg(test)]
    pub fn new(seconds: u64) -> Result<Self> { Self::for_profile(Profile::Diagnostic, seconds) }
    pub fn for_profile(profile: Profile, seconds: u64) -> Result<Self> {
        ensure!((3..=profile.max_seconds()).contains(&seconds),
            "{} session duration must be 3..{} seconds", profile.name(), profile.max_seconds());
        // 60 video ticks/s, reserve 8 records per tick, plus 15 s drain margin.
        // Handoff saturation still fails closed; this is capacity, not a measured rate.
        let journal_records = if profile.detailed() { 60 * (seconds + 15) * 8 }
            else { seconds + 16 }; // at most one sample/s plus the drained final sample
        // 12 Mbit/s video cap plus 2 Mbit/s PCM/overhead allowance,
        // doubled with 30 s headroom. The explicit limit is enforced by ffmpeg.
        let recording_bytes = ((RATE + 2_000_000) / 8) * (seconds + 30) * 2;
        Ok(Self { profile, seconds, journal_records, recording_bytes })
    }
    pub fn receiver_lifetime(self) -> u64 {
        self.seconds + if self.profile.detailed() { 90 } else { 180 }
    }
}

#[test]
fn long_session_budget_has_finite_caps() {
    let budget = Budget::new(MAX_SECONDS).unwrap();
    assert_eq!(budget.journal_records, 295_200);
    assert_eq!(budget.recording_bytes, 2_205_000_000);
    assert!(Budget::new(MAX_SECONDS + 1).is_err());
    let p = Budget::for_profile(Profile::Product, MAX_PRODUCT_SECONDS).unwrap();
    assert_eq!(p.journal_records, 3616);
    assert_eq!(p.recording_bytes, 12_705_000_000);
    assert_eq!(p.receiver_lifetime(), 3780);
    assert!(Budget::for_profile(Profile::Product, 3601).is_err());
    assert!(Budget::for_profile(Profile::Product, 2).is_err());
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Config {
    pub budget: Budget,
    pub output: Output,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Output {
    Loopback,
    Remote(Option<ProductionBackend>),
}
impl Output {
    pub fn new(mode: Mode, backend: Option<ProductionBackend>) -> Result<Self> {
        match (mode, backend) {
            (Mode::Loopback, None) => Ok(Self::Loopback),
            (Mode::Remote, backend) => Ok(Self::Remote(backend)),
            (Mode::Loopback, Some(_)) => anyhow::bail!("production requires remote receiver"),
        }
    }
    pub fn remote(self) -> bool { matches!(self, Self::Remote(_)) }
    pub fn production(self) -> bool { matches!(self, Self::Remote(Some(_))) }
}

#[test]
fn local_session_cannot_request_remote_production() {
    assert!(Output::new(Mode::Loopback, Some(ProductionBackend::Software)).is_err());
}
