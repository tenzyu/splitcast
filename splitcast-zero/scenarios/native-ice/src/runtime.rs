//! Scenario-owned media session; diagnostics are callers, not the runtime.
use anyhow::{Context, Result, ensure};
use crate::lifecycle::{Proof, Session};
use crate::journal::{AttemptOutcome, Journal, Record};
use crate::{recorder::Recorder, capture::Capture, bundle, production::{Production, ProductionBackend, ProductionConfig}};
use splitcast_zero_capture_lease::{Epoch, now_ns};
use splitcast_zero_encoding::vaapi::VISIBLE;
use splitcast_zero_flestr::{Source, Update, av_provider, diagnostic_display};
use splitcast_zero_transport as ice;
use flestr_media::{BackendChoice, VideoConfig};
use std::sync::Arc;
use flestr::{
    AudioConfig, AudioMode, Change, Control, Cut, FrameRate, LiveCaptureParts,
    LiveVideoAuditEvent, LiveEncodeOutcome, MediaReceivePolicy, PeerKeys, PlayoutDeadline,
    SenderHandle,
    ReceiverConfig, ReceiverHandle, SenderConfig, SenderExtent, SenderMedia, WireEndOutcome,
    media::{Admission, MediaInput, MediaSink, VideoLayout, VideoAdmissionStatus},
    net::{Driver, KeyPair, DEFAULT_BUFFER_BYTES},
    parameters::{BitRate, VideoBitRateLimit},
};
use flestr_media::{GopPolicy, VideoCodec};
use std::{collections::{BTreeMap, BTreeSet, VecDeque}, net::UdpSocket,
    sync::{Mutex, atomic::{AtomicBool, Ordering}}, time::{Duration, Instant}};

#[derive(Default, Debug)]
struct Received {
    video: usize,
    joins: usize,
    bytes: usize,
    audio: usize,
    last_pts: Option<u64>,
    nonmonotonic: usize,
}
#[derive(Clone, Default)]
struct Counter(Arc<Mutex<Received>>);
impl MediaSink for Counter {
    fn offer(&self, input: MediaInput) -> Admission {
        let mut r=self.0.lock().unwrap();
        match input {
            MediaInput::Compressed(pic)=>{
                if r.last_pts.is_some_and(|p|p>=pic.pts_us()) { r.nonmonotonic+=1; }
                r.last_pts=Some(pic.pts_us());
                r.video+=1;
                r.joins+=usize::from(pic.as_join().is_some());
                r.bytes+=pic.data().len();
            }
            MediaInput::Pcm(_)=>r.audio+=1,
        }
        Admission::Accepted
    }
}

// Submission/retirement correspondence is a streaming invariant, not a
// second per-frame journal. The queue contains only outstanding identities.
const OUTSTANDING_LIMIT: usize = 1024;
const MIN_UNIQUE: usize = 10;

struct Audit {
    submitted: usize,
    admitted: usize,
    used: BTreeSet<u64>,
    failed: usize,
    encoded: usize,
    gaps: usize,
    pending: VecDeque<u64>,
    consistent: bool,
}
impl Default for Audit {
    fn default() -> Self {
        Self {
            submitted: 0, admitted: 0, used: BTreeSet::new(), failed: 0,
            encoded: 0, gaps: 0, pending: VecDeque::with_capacity(OUTSTANDING_LIMIT),
            consistent: true,
        }
    }
}
impl Audit {
    fn consume(&mut self, event: LiveVideoAuditEvent) {
        match event {
            LiveVideoAuditEvent::Submitted { tick, capture_id, .. } => {
                self.submitted += 1;
                if self.used.len() < MIN_UNIQUE { self.used.insert(capture_id); }
                if self.pending.len() < OUTSTANDING_LIMIT { self.pending.push_back(tick); }
                else { self.consistent = false; }
            }
            LiveVideoAuditEvent::Encoded { tick, outcome } => {
                self.encoded += 1;
                self.admitted += usize::from(matches!(outcome, LiveEncodeOutcome::Completed(VideoAdmissionStatus::Admitted { .. })));
                self.failed += usize::from(matches!(outcome, LiveEncodeOutcome::Failed));
                if self.pending.pop_front() != Some(tick) { self.consistent = false; }
            }
            LiveVideoAuditEvent::Gap(_) => self.gaps += 1,
            _ => {}
        }
    }
    fn trace_complete(&self) -> bool {
        self.consistent && self.pending.is_empty() && self.submitted == self.encoded
    }
}

#[test]
fn retirement_correspondence_is_streaming_and_fail_closed() {
    let mut audit = Audit::default();
    for tick in 0..20_000 {
        audit.consume(LiveVideoAuditEvent::Submitted { tick, pts_us: tick * 16666, capture_id: tick });
        audit.consume(LiveVideoAuditEvent::Encoded { tick, outcome: LiveEncodeOutcome::Completed(VideoAdmissionStatus::Admitted { join: true }) });
    }
    assert_eq!(audit.submitted, 20_000);
    assert_eq!(audit.used.len(), MIN_UNIQUE);
    assert!(audit.trace_complete());
    audit.consume(LiveVideoAuditEvent::Submitted { tick: 20_000, pts_us: 0, capture_id: 1 });
    audit.consume(LiveVideoAuditEvent::Encoded { tick: 20_001, outcome: LiveEncodeOutcome::Skipped });
    assert!(!audit.trace_complete());
}

#[test]
fn retirement_backlog_is_bounded_and_overflow_cannot_pass() {
    let mut audit = Audit::default();
    for tick in 0..=OUTSTANDING_LIMIT as u64 {
        audit.consume(LiveVideoAuditEvent::Submitted { tick, pts_us: 0, capture_id: 1 });
    }
    assert_eq!(audit.pending.len(), OUTSTANDING_LIMIT);
    for tick in 0..=OUTSTANDING_LIMIT as u64 {
        audit.consume(LiveVideoAuditEvent::Encoded { tick, outcome: LiveEncodeOutcome::Skipped });
    }
    assert!(!audit.trace_complete());
}

/// Finite, explicitly requested isolation horizon. The media scheduler does
/// not use this value. It sizes evidence and remote child lifetime only.
pub const MAX_SECONDS: u64 = 600;
pub const MAX_PRODUCT_SECONDS: u64 = 3600;
const RATE: u64 = 12_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile { Diagnostic, Product }
impl Profile {
    pub fn max_seconds(self) -> u64 {
        match self { Self::Diagnostic => MAX_SECONDS, Self::Product => MAX_PRODUCT_SECONDS }
    }
    pub fn detailed(self) -> bool { self == Self::Diagnostic }
    pub fn name(self) -> &'static str {
        match self { Self::Diagnostic => "diagnostic", Self::Product => "product-summary" }
    }
}

#[derive(Clone, Copy)]
struct Budget {
    profile: Profile,
    seconds: u64,
    journal_records: u64,
    recording_bytes: u64,
}
impl Budget {
    #[cfg(test)]
    fn new(seconds: u64) -> Result<Self> { Self::for_profile(Profile::Diagnostic, seconds) }
    fn for_profile(profile: Profile, seconds: u64) -> Result<Self> {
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
    fn receiver_lifetime(self) -> u64 {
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
pub enum Mode { Remote, Loopback }


mod hosts;
use hosts::*;
mod media;
mod composition;
mod runner;
pub use runner::run;
