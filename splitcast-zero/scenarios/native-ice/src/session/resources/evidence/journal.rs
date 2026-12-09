//! Session-local observation journal. The scenario observer never waits for
//! storage capacity or performs file I/O while offering records.
use anyhow::{Context, Result, ensure};
use flestr::LiveVideoAuditEvent;
use crate::session::Profile;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, DirBuilder, File, OpenOptions},
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, SyncSender, TrySendError},
    thread,
    time::{Duration, Instant},
};

const CHANNEL_CAPACITY: usize = 1024;
const MAX_LINE_BYTES: usize = 1024;

#[derive(Clone, Copy, Debug)]
pub(crate) enum AttemptOutcome {
    Published { capture_id: u64, generation: u64, vpp_ns: u64 },
    NoOffer,
    PoolBusy,
    InputFull,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Summary {
    pub observed_us: u64,
    pub terminal: bool,
    pub attempts: u64,
    pub published: u64,
    pub no_offer: u64,
    pub pool_busy: u64,
    pub input_full: u64,
    pub submitted: u64,
    pub encoded: u64,
    pub admitted: u64,
    pub failed: u64,
    pub gaps: u64,
    pub audit_dropped: u64,
    pub synchronized: u64,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Record {
    Summary(Summary),
    Audit { event: LiveVideoAuditEvent, observed_us: u64 },
    Attempt { tick: u64, start_us: u64, finish_us: u64, due_us: Option<u64>, outcome: AttemptOutcome },
    Native { tick: u64, generation: u64, start_us: u64, finish_us: u64,
        recreated: bool, requested_bps: u64, applied_bps: u64 },
}

impl Record {
    fn value(self) -> Value {
        match self {
            Self::Summary(c) =>
                json!({"kind":"summary","observed_us":c.observed_us,"terminal":c.terminal,
                    "attempts":c.attempts,"published":c.published,"no_offer":c.no_offer,
                    "pool_busy":c.pool_busy,"input_full":c.input_full,"submitted":c.submitted,
                    "encoded":c.encoded,"admitted":c.admitted,"failed":c.failed,"gaps":c.gaps,
                    "audit_dropped":c.audit_dropped,"synchronized":c.synchronized}),
            Self::Audit { event, observed_us } => match event {
                LiveVideoAuditEvent::Submitted { tick, pts_us, capture_id } =>
                    json!({"kind":"submitted","tick":tick,"pts_us":pts_us,"capture_id":capture_id,"observed_us":observed_us}),
                LiveVideoAuditEvent::Encoded { tick, outcome } =>
                    json!({"kind":"encoded","tick":tick,"outcome":format!("{outcome:?}"),"observed_us":observed_us}),
                LiveVideoAuditEvent::Gap(gap) =>
                    json!({"kind":"gap","first":gap.first,"end":gap.end,"reason":format!("{:?}",gap.reason),"observed_us":observed_us}),
                LiveVideoAuditEvent::Update { capture_id, source_timestamp_us, arrival_us } =>
                    json!({"kind":"update","capture_id":capture_id,"source_timestamp_us":source_timestamp_us,"arrival_us":arrival_us,"observed_us":observed_us}),
            },
            Self::Attempt { tick, start_us, finish_us, due_us, outcome } => {
                let detail = match outcome {
                    AttemptOutcome::Published { capture_id, generation, vpp_ns } =>
                        json!({"status":"published","capture_id":capture_id,"generation":generation,"vpp_ns":vpp_ns}),
                    AttemptOutcome::NoOffer => json!({"status":"no_offer"}),
                    AttemptOutcome::PoolBusy => json!({"status":"pool_busy"}),
                    AttemptOutcome::InputFull => json!({"status":"input_full"}),
                };
                json!({"kind":"attempt","tick":tick,"start_us":start_us,"finish_us":finish_us,"due_us":due_us,"outcome":detail})
            }
            Self::Native { tick, generation, start_us, finish_us, recreated, requested_bps, applied_bps } =>
                json!({"kind":"native","tick":tick,"generation":generation,"start_us":start_us,"finish_us":finish_us,
                    "recreated":recreated,"requested_bps":requested_bps,"applied_bps":applied_bps}),
        }
    }
}

struct Handoff {
    tx: SyncSender<(u64, Record)>,
    attempted: u64,
    accepted: u64,
    limit: u64,
}

impl Handoff {
    fn offer(&mut self, record: Record) {
        let seq = self.attempted;
        self.attempted += 1;
        // After the first loss, preserve a contiguous recoverable prefix.
        // Count all further attempted records without queueing them.
        if seq == self.accepted && seq < self.limit && self.tx.try_send((seq, record)).is_ok() {
            self.accepted += 1;
        }
    }
}

struct WriterReport {
    count: u64,
    sha256: String,
}

fn write_records(mut file: File, rx: Receiver<(u64, Record)>, run_id: String) -> Result<WriterReport> {
    let mut hash = Sha256::new();
    let mut count = 0;
    for (seq, record) in rx {
        ensure!(seq == count, "journal sequence discontinuity");
        let mut line = serde_json::to_vec(&json!({"run_id":run_id,"seq":seq,"record":record.value()}))?;
        line.push(b'\n');
        ensure!(line.len() <= MAX_LINE_BYTES, "journal record exceeds byte bound");
        file.write_all(&line)?;
        hash.update(&line);
        count += 1;
    }
    file.sync_all()?;
    Ok(WriterReport { count, sha256: format!("{:x}", hash.finalize()) })
}

fn run_id() -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("run identity entropy: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Immutable identity of a run, independently owned from its writer.
pub(in crate::session) struct RunDirectory {
    pub id: String,
    pub root: PathBuf,
    pub sender: PathBuf,
}
impl RunDirectory {
    pub(crate) fn create_default() -> Result<Self> {
        let root = match std::env::var_os("ZC_EVIDENCE_ROOT") {
            Some(path) => PathBuf::from(path),
            None => {
                let state = match std::env::var_os("XDG_STATE_HOME") {
                    Some(path) => PathBuf::from(path),
                    None => PathBuf::from(std::env::var_os("HOME").context("HOME required")?).join(".local/state"),
                };
                state.join("splitcast-zero/runs")
            }
        };
        Self::create(&root)
    }
    fn create(base: &Path) -> Result<Self> {
        let id = run_id()?;
        fs::create_dir_all(base)?;
        let root = base.join(&id);
        DirBuilder::new().mode(0o700).create(&root)?;
        let sender = root.join("sender");
        DirBuilder::new().mode(0o700).create(&sender)?;
        Ok(Self { id, root, sender })
    }
}

pub(crate) struct Journal {
    profile: Profile,
    summary_terminal: bool,
    profile_valid: bool,
    run_id: String,
    dir: PathBuf,
    handoff: Handoff,
    done: Receiver<Result<WriterReport>>,
}

impl Journal {
    pub(crate) fn open_run(run: &RunDirectory, limit: u64, profile: Profile) -> Result<Self> {
        Self::open_in(run, CHANNEL_CAPACITY, limit, profile)
    }

    #[cfg(test)]
    fn open(root: &Path, capacity: usize, limit: u64) -> Result<Self> {
        Self::open_profile(root, capacity, limit, Profile::Diagnostic)
    }

    #[cfg(test)]
    fn open_profile(root: &Path, capacity: usize, limit: u64, profile: Profile) -> Result<Self> {
        Self::open_in(&RunDirectory::create(root)?, capacity, limit, profile)
    }

    fn open_in(run: &RunDirectory, capacity: usize, limit: u64, profile: Profile) -> Result<Self> {
        let run_id = run.id.clone();
        let dir = run.sender.clone();
        let file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(dir.join("events.jsonl"))?;
        let (tx, rx) = mpsc::sync_channel(capacity);
        let (report_tx, done) = mpsc::sync_channel(1);
        let writer_id = run_id.clone();
        thread::Builder::new().name("zero-evidence".into()).spawn(move || {
            let _ = report_tx.send(write_records(file, rx, writer_id));
        })?;
        Ok(Self { profile, summary_terminal: false, profile_valid: true, run_id, dir, handoff: Handoff { tx, attempted: 0, accepted: 0, limit }, done })
    }

    #[cfg(test)]
    pub(crate) fn identity(&self) -> (&str, &Path) { (&self.run_id, &self.dir) }

    fn accept_profile(&mut self, record: Record) -> bool {
        let valid = match (self.profile, record) {
            (Profile::Product, Record::Summary(s)) if !self.summary_terminal => {
                self.summary_terminal = s.terminal;
                true
            }
            (Profile::Diagnostic, Record::Summary(_)) | (Profile::Product, _) => false,
            (Profile::Diagnostic, _) => true,
        };
        self.profile_valid &= valid;
        valid
    }

    pub(crate) fn offer(&mut self, record: Record) {
        if self.accept_profile(record) { self.handoff.offer(record); }
    }

    /// Only for already-drained media. A bulk tail must not fill the queue
    /// solely because it is replayed faster than the writer can persist it.
    pub(crate) fn offer_after_drain(&mut self, record: Record, deadline: Instant) {
        if !self.accept_profile(record) { return; }
        let h = &mut self.handoff;
        let seq = h.attempted;
        h.attempted += 1;
        if seq != h.accepted || seq >= h.limit { return; }
        loop {
            match h.tx.try_send((seq, record)) {
                Ok(()) => { h.accepted += 1; return; }
                Err(TrySendError::Full(_)) if Instant::now() < deadline =>
                    thread::sleep(Duration::from_millis(1)),
                Err(_) => return,
            }
        }
    }

    /// This receipt certifies only this sender observer, not receiver playout,
    /// recorder completion, physical acceptance or whole-session success.
    /// No receipt is issued after loss, writer failure, timeout or a failed
    /// diagnostic. A missing receipt leaves the journal prefix recoverable.
    pub(crate) fn finish(self, session_ok: bool, timeout: Duration) -> Result<()> {
        let Self { profile, summary_terminal, profile_valid, run_id, dir, handoff, done } = self;
        let Handoff { tx, attempted, accepted, .. } = handoff;
        drop(tx);
        println!("ZC_JOURNAL_ACCOUNTING run_id={run_id} attempted={attempted} accepted={accepted} dropped={}", attempted-accepted);
        let report = done.recv_timeout(timeout).context("journal flush deadline/disconnect")??;
        ensure!(report.count == accepted, "writer count mismatch");
        println!("ZC_JOURNAL run_id={run_id} attempted={attempted} persisted={} dropped={}",
            report.count, attempted - accepted);
        ensure!(session_ok, "session incomplete; no sender observer receipt");
        ensure!(profile_valid && (profile.detailed() || summary_terminal), "invalid or incomplete journal profile");
        ensure!(attempted == accepted, "journal overflow; no sender observer receipt");
        let receipt = json!({"schema":1,"scope":"sender-observer","run_id":run_id,
            "attempted":attempted,"persisted":report.count,"dropped":0,"sha256":report.sha256,
            "profile":profile.name(),"observer_complete":true,"diagnostic_complete":profile.detailed()});
        let pending = dir.join("journal-receipt.tmp");
        let final_path = dir.join("journal-receipt.json");
        let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&pending)?;
        serde_json::to_writer(&mut file, &receipt)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        fs::rename(&pending, &final_path)?;
        if let Err(error) = File::open(&dir).and_then(|d| d.sync_all()) {
            let _ = fs::remove_file(&final_path);
            return Err(error).context("sender receipt visibility not durable");
        }
        Ok(())
    }
}

pub(crate) fn write_status(dir: &Path, status: &Value) -> Result<()> {
    let pending = dir.join("session-status.tmp");
    let final_path = dir.join("session-status.json");
    let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&pending)?;
    serde_json::to_writer(&mut file, status)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    fs::rename(&pending, &final_path)?;
    if let Err(error) = File::open(dir).and_then(|d| d.sync_all()) {
        let _ = fs::remove_file(&final_path);
        return Err(error).context("session status visibility not durable");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(tick: u64) -> Record {
        Record::Audit { event: LiveVideoAuditEvent::Submitted { tick, pts_us: tick * 100, capture_id: 7 }, observed_us: tick * 100 }
    }

    #[test]
    fn saturation_preserves_prefix_without_waiting() {
        let (tx, rx) = mpsc::sync_channel(1);
        let mut h = Handoff { tx, attempted: 0, accepted: 0, limit: 8 };
        h.offer(record(0));
        h.offer(record(1));
        assert_eq!(rx.try_recv().unwrap().0, 0);
        h.offer(record(2));
        assert!(rx.try_recv().is_err());
        assert_eq!((h.attempted, h.accepted), (3, 1));
    }

    #[test]
    fn receipt_binds_real_journal_and_rejects_incomplete_runs() -> Result<()> {
        let root = std::env::temp_dir().join(format!("zero-journal-test-{}", run_id()?));
        struct Cleanup(PathBuf);
        impl Drop for Cleanup { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }
        let _cleanup = Cleanup(root.clone());
        for (limit, diagnostic_ok, expected_complete) in [(8, true, true), (2, true, false), (8, false, false)] {
            let mut j = Journal::open(&root, 8, limit)?;
            let (id, dir) = j.identity();
            let (id, dir) = (id.to_owned(), dir.to_owned());
            for tick in 0..3 { j.offer(record(tick)); }
            assert_eq!(j.finish(diagnostic_ok, Duration::from_secs(2)).is_ok(), expected_complete);
            let bytes = fs::read(dir.join("events.jsonl"))?;
            assert_eq!(bytes.last(), Some(&b'\n'));
            let rows: Vec<Value> = bytes[..bytes.len()-1].split(|b| *b == b'\n')
                .map(serde_json::from_slice).collect::<std::result::Result<_,_>>()?;
            assert_eq!(rows.len() as u64, 3.min(limit));
            for (seq, row) in rows.iter().enumerate() {
                assert_eq!(row["run_id"], id);
                assert_eq!(row["seq"], seq);
                assert_eq!(row["record"]["tick"], seq);
            }
            let receipt = dir.join("journal-receipt.json");
            assert_eq!(receipt.exists(), expected_complete);
            if expected_complete {
                let receipt: Value = serde_json::from_slice(&fs::read(receipt)?)?;
                assert_eq!(receipt["sha256"], format!("{:x}", Sha256::digest(&bytes)));
                assert_eq!(receipt["persisted"], 3);
                assert_eq!(receipt["scope"], "sender-observer");
            }
        }
        Ok(())
    }
    #[test]
    fn product_summary_is_bounded_and_never_claims_diagnostic_evidence() -> Result<()> {
        let root = std::env::temp_dir().join(format!("zero-product-journal-{}", run_id()?));
        struct Cleanup(PathBuf);
        impl Drop for Cleanup { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }
        let _cleanup = Cleanup(root.clone());
        for (terminal, wrong_profile, expected) in [(true, false, true), (false, false, false), (true, true, false)] {
            let mut j = Journal::open_profile(&root, 4096, 3616, Profile::Product)?;
            let dir = j.identity().1.to_owned();
            for second in 0..3600 {
                j.offer(Record::Summary(Summary { observed_us: second * 1_000_000, attempts: second * 60,
                    ..Summary::default() }));
            }
            if terminal {
                j.offer(Record::Summary(Summary { observed_us: 3_600_000_000, terminal: true, ..Summary::default() }));
            }
            if wrong_profile { j.offer(record(0)); }
            assert_eq!(j.finish(true, Duration::from_secs(5)).is_ok(), expected);
            assert!(fs::metadata(dir.join("events.jsonl"))?.len() <= 3616 * MAX_LINE_BYTES as u64);
            let receipt = dir.join("journal-receipt.json");
            assert_eq!(receipt.exists(), expected);
            if expected {
                let value: Value = serde_json::from_slice(&fs::read(receipt)?)?;
                assert_eq!(value["persisted"], 3601);
                assert_eq!(value["profile"], "product-summary");
                assert_eq!(value["observer_complete"], true);
                assert_eq!(value["diagnostic_complete"], false);
            }
        }
        Ok(())
    }

}
