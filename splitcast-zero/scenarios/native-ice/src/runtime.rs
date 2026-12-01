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
use std::{collections::{BTreeSet, VecDeque}, net::UdpSocket,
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
const RATE: u64 = 12_000_000;

#[derive(Clone, Copy)]
struct Budget {
    seconds: u64,
    journal_records: u64,
    recording_bytes: u64,
}
impl Budget {
    fn new(seconds: u64) -> Result<Self> {
        ensure!((3..=MAX_SECONDS).contains(&seconds), "isolated session duration must be 3..{MAX_SECONDS} seconds");
        // 60 video ticks/s, reserve 8 records per tick, plus 15 s drain margin.
        // Handoff saturation still fails closed; this is capacity, not a measured rate.
        let journal_records = 60 * (seconds + 15) * 8;
        // 12 Mbit/s video cap plus 2 Mbit/s PCM/overhead allowance,
        // doubled with 30 s headroom. The explicit limit is enforced by ffmpeg.
        let recording_bytes = ((RATE + 2_000_000) / 8) * (seconds + 30) * 2;
        Ok(Self { seconds, journal_records, recording_bytes })
    }
}

#[test]
fn long_session_budget_has_finite_caps() {
    let budget = Budget::new(MAX_SECONDS).unwrap();
    assert_eq!(budget.journal_records, 295_200);
    assert_eq!(budget.recording_bytes, 2_205_000_000);
    assert!(Budget::new(MAX_SECONDS + 1).is_err());
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode { Remote, Loopback }

/// The only operator entry point. Physical use remains explicitly isolated.
pub fn run(mode: Mode, seconds: u64, production_backend: Option<ProductionBackend>, stop: &AtomicBool) -> Result<()> {
    ensure!(std::env::var("ZC_ISOLATED_PROBE").as_deref()==Ok("1"),"isolated test only");
    ensure!(!cfg!(debug_assertions), "physical session requires --release");
    let budget = Budget::new(seconds)?;
    let remote = mode == Mode::Remote;
    ensure!(remote || production_backend.is_none(), "production requires remote receiver");
    let ssh = if remote { Some(ice::SshPeer::from_env()?) } else { None };
    let mut journal = Journal::open_default(budget.journal_records)?;
    let (run_id, dir) = journal.identity();
    let (run_id, dir) = (run_id.to_owned(), dir.to_owned());
    println!("ZC_RUN_ID {run_id} sender_evidence={}", dir.display());
    let mut session = Session::new(remote, production_backend.is_some());
    let mut capture = None;
    let mut production = None;
    let result = (|| -> Result<()> {
        let config = if let Some(ssh) = &ssh {
            let config = ice::IceConfig::resolve(ssh)?;
            crate::remote::preflight(ssh, config.receiver())?;
            Some(config)
        } else { None };
        let production_config = match (ssh.as_ref(), production_backend) {
            (Some(ssh), Some(backend)) => Some(ProductionConfig::resolve(ssh, backend)?),
            _ => None,
        };
        let display = diagnostic_display()?;
        capture = Some(Capture::launch(dir.parent().context("run directory")?)?);
        let epoch = capture.as_mut().unwrap().ready(stop)?;
        let serial = crate::audio::discover(capture.as_ref().unwrap().process_group(), stop)?;
        let source = Source::new_vaapi(display, epoch.clone())?;
        run_session(ssh.as_ref().zip(config), production_config, &mut production, budget, source, epoch, serial,
            &mut journal, &mut session, stop)
    })();
    if stop.load(Ordering::Relaxed) { session.note_operator_stop(); }
    session.cleanup(result.is_ok());
    let release = match capture.as_mut() { Some(c) => c.release(), None => Ok(()) };
    if capture.is_some() {
        session.completion.authorization_released = if release.is_ok() { Proof::Verified } else { Proof::Unknown };
    }
    let evidence = journal.finish(result.is_ok(), Duration::from_secs(5));
    // Capture and audio are sealed and the GPU pool has left scope. Only
    // now wait for the optional production decode/hash/cleanup.
    if let Some(mut child) = production.take() {
        if result.is_ok() && release.is_ok() && session.completion.production_flush != Proof::Failed {
            match child.finish() {
                Ok(()) => session.completion.production_flush = Proof::Verified,
                Err(error) => {
                    session.completion.production_flush = Proof::Failed;
                    eprintln!("ZC_PRODUCTION_FAILED {error:#}");
                }
            }
        }
    }
    let collected = match &ssh {
        Some(ssh) => bundle::collect(ssh, &run_id, dir.parent().unwrap(),
            result.is_ok() && release.is_ok(), production_backend.is_some()).map(Some),
        None => Ok(None),
    };
    if let Ok(Some(report)) = &collected {
        if session.completion.receiver_exit == Proof::Verified {
            session.completion.receiver_playout = if report["receiver_playout"] == true { Proof::Verified } else { Proof::Failed };
        }
        session.completion.recording_verified = if report["recording_verified"] == true { Proof::Verified } else { Proof::Failed };
        if production_backend.is_some() {
            session.completion.production_verified = if session.completion.production_flush == Proof::Verified
                && report["production_verified"] == true { Proof::Verified } else { Proof::Failed };
        }
    }
    let media_ok = result.is_ok() && release.is_ok() && collected.is_ok();
    let mut report = session.terminal(evidence.is_ok(), media_ok, &run_id);
    if let Ok(Some(remote)) = &collected {
        report["audio_signal_observed"] = remote["audio_signal_observed"].clone();
        if production_backend.is_some() {
            report["production_performance_gate"] = remote["production"]["performance_gate"].clone();
        }
    }
    report["failures"] = serde_json::json!({
        "media": result.as_ref().err().map(|e|format!("{e:#}")),
        "authorization": release.as_ref().err().map(|e|format!("{e:#}")),
        "journal": evidence.as_ref().err().map(|e|format!("{e:#}")),
        "remote_evidence": collected.as_ref().err().map(|e|format!("{e:#}")),
    });
    crate::journal::write_status(&dir, &report)?;
    println!("ZC_SESSION_STATUS {report}");
    if remote {
        println!("ZC_RECORDING_REMOTE ~/.local/share/splitcast-zero/runs/{run_id}/recorder/recording.mkv");
    }
    result?;
    release?;
    evidence?;
    collected?;
    ensure!(report["completion_verified"] == true, "session incomplete: inspect run evidence");
    Ok(())
}

fn run_session(peer:Option<(&ice::SshPeer, ice::IceConfig)>, production_config:Option<ProductionConfig>, production:&mut Option<Production>, resources:Budget, mut source:Source,
    epoch:Arc<Epoch>, audio_serial:u64, journal:&mut Journal, lifecycle:&mut Session, stop:&AtomicBool) -> Result<()> {
    let remote=peer.is_some();
    // Manual high-capacity loopback transport isolates fixed-rate encoder
    // behavior from WAN congestion. Not a proposed deployment configuration.
    let config=VideoConfig{codec:VideoCodec::H264,backend:BackendChoice::Require(av_provider::BACKEND),
        bitrate_limit_bps:RATE,gop:GopPolicy::default()};
    let layout=VideoLayout::new(VISIBLE.0,VISIBLE.1,FrameRate::new(60,1)?)?;
    let seconds=resources.seconds;
    let active_duration=Duration::from_secs(seconds);
    let native_timing=Arc::new(av_provider::NativeTimingAudit::new(1024));
    source.set_native_timing_audit(native_timing.clone());
    let sink=Counter::default();
    let mut recorder=None;
    let (sender,sender_keys,rx,mut remote_receiver)=if let Some((ssh,config))=peer {
        let (driver,keys,receiver)=ice::connect(ssh, config, journal.identity().0, 0, seconds+90)?;
        recorder=Some(Recorder::start(ssh, journal.identity().0, seconds, resources.recording_bytes)?);
        if let Some(config) = production_config {
            match Production::start(ssh, config, journal.identity().0, seconds) {
                Ok(child) => *production=Some(child),
                Err(error) => { lifecycle.completion.production_flush = Proof::Failed; eprintln!("ZC_PRODUCTION_FAILED {error:#}"); }
            }
        }
        (driver,keys,None,Some(receiver))
    } else {
        let tx=UdpSocket::bind("127.0.0.1:0")?;
        let rx=UdpSocket::bind("127.0.0.1:0")?;
        let (tx_addr,rx_addr)=(tx.local_addr()?,rx.local_addr()?);
        let (tx_key,rx_key)=(KeyPair::generate()?,KeyPair::generate()?);
        let sender=Driver::from_socket(tx,rx_addr,DEFAULT_BUFFER_BYTES)?;
        let receiver=Driver::from_socket(rx,tx_addr,DEFAULT_BUFFER_BYTES)?;
        let receiver_keys=PeerKeys::new(rx_key.private,tx_key.public);
        let sender_keys=PeerKeys::new(tx_key.private,rx_key.public);
        let rx=ReceiverHandle::spawn(receiver,receiver_keys,ReceiverConfig::default(),
            MediaReceivePolicy::compressed(),sink.clone(),None)?;
        (sender,sender_keys,Some(rx),None)
    };
    if stop.load(Ordering::Relaxed) {
        lifecycle.cancel_startup();
        anyhow::bail!("operator stopped before sender startup");
    }
    let transport=SenderConfig::default()
        .with_video_bitrate_limit(VideoBitRateLimit::from_bps(RATE)?);
    // Do not use the loopback's artificial pacing on a real link.
    let transport=if remote {transport} else {transport
        .with_sender_pacer_rate(Control::Manual(BitRate::from_bps(100_000_000)?))
        .with_sender_playout_deadline(Control::Manual(PlayoutDeadline::from_micros(250_000)?))};
    let (parts,events)=SenderHandle::spawn_live_audited(sender,sender_keys,
        transport,SenderMedia{layout,video:source.video_mode(config,layout,remote)?,
            audio:AudioMode::ClockedPcm { wire: AudioConfig::pcm().channels(2), device_hz: std::num::NonZeroU32::new(crate::audio::HZ).unwrap() },extent:SenderExtent::Live})?;
    let LiveCaptureParts{handle,mut video,..}=parts;
    let mut budget=handle.video_tick_budget();
    let clock=match handle.started().wait_timeout(Duration::from_secs(if remote {12} else {6})) {
        Some(Ok(clock))=>clock,
        outcome=>{
            if let Some(receiver)=&mut remote_receiver { receiver.request_abort(); }
            let _=handle.abort().wait_timeout(Duration::from_secs(6));
            anyhow::bail!("sender start failed after UDP connection: {outcome:?}");
        }
    };
    let mut audio = match crate::audio::AudioCapture::start(audio_serial, &handle, clock.clone()) {
        Ok(audio) => audio,
        Err(error) => { let _ = handle.abort().wait_timeout(Duration::from_secs(6)); return Err(error); }
    };
    println!("MANAGED_OPENED loopback={} rate_cap={RATE} adaptive_recreation={remote} seconds={seconds} debug_assertions={} layout={layout:?}",!remote,cfg!(debug_assertions));
    lifecycle.ready(Instant::now(), active_duration);
    let mut next_control_poll=Instant::now();
    let mut last_attempt=None;
    let (mut attempts,mut published,mut misses,mut busy,mut full)=(0,0,0,0,0);
    let mut audit=Audit::default();
    let (mut budget_late,mut publish_late)=(0,0);
    let result=(||->Result<()> {
        loop {
            let now=Instant::now();
            if lifecycle.poll(now, stop.load(Ordering::Relaxed)).is_some() { break; }
            if now>=next_control_poll {
                next_control_poll=now+Duration::from_millis(250);
                audio.check()?;
                if lifecycle.completion.production_flush != Proof::Failed {
                    if let Some(p) = production.as_mut() { if let Err(error) = p.poll() {
                        lifecycle.completion.production_flush = Proof::Failed;
                        eprintln!("ZC_PRODUCTION_FAILED {error:#}");
                        // Do not join or wait for the OBS child on the active media path.
                    } }
                }
                if let Some(recorder)=&mut recorder {
                    if let Some(status)=recorder.poll_exit()? {
                        lifecycle.completion.recorder_flush=Proof::Failed;
                        anyhow::bail!("recorder exited before source seal: {status}");
                    }
                }
                if let Some(receiver)=&mut remote_receiver {
                    if let Some(status)=receiver.poll_exit()? {
                        lifecycle.completion.receiver_exit=Proof::Failed;
                        anyhow::bail!("receiver exited before source seal: {status}");
                    }
                }
            }
            ensure!(epoch.is_current(),"source epoch revoked");
            for event in events.try_iter() {
                journal.offer(Record::Audit { event, observed_us: clock.sender_time_us(Instant::now()) });
                audit.consume(event);
            }
            native_timing.drain(|r| journal.offer(Record::Native {
                tick:r.tick, generation:r.generation, start_us:clock.sender_time_us(r.started),
                finish_us:clock.sender_time_us(r.finished), recreated:r.recreated,
                requested_bps:r.requested_bps, applied_bps:r.applied_bps,
            }))?;
            let state=budget.snapshot_and_update();
            if let Some(b)=*state {
                // Existing upstream watch is advisory; coalescing is allowed.
                // At most one attempt per observed eligible tick, no retries,
                // no wall-clock cadence, no catch-up. A missed/unused update
                // does not imply that an actual encoder reservation existed.
                if b.byte_allowance>0 && !b.recovery_deferred
                    && last_attempt.is_none_or(|t|b.tick>t) {
                    last_attempt=Some(b.tick);
                    attempts+=1;
                    let started=Instant::now();
                    let due=clock.video_due(b.tick);
                    budget_late+=usize::from(due.is_some_and(|d|started>=d));
                    let update=source.update(&mut video,&handle,b.tick,now_ns()+6_000_000)?;
                    let finished=Instant::now();
                    let outcome=match update {
                        Update::Published{frame,capture_id,vpp_ns}=>{
                            published+=1;
                            publish_late+=usize::from(due.is_some_and(|d|finished>=d));
                            AttemptOutcome::Published{capture_id,generation:frame.generation,vpp_ns}
                        }
                        Update::NoOffer=>{ misses+=1; AttemptOutcome::NoOffer }
                        Update::PoolBusy=>{ busy+=1; AttemptOutcome::PoolBusy }
                        Update::InputFull=>{ full+=1; AttemptOutcome::InputFull }
                    };
                    journal.offer(Record::Attempt { tick:b.tick, start_us:clock.sender_time_us(started),
                        finish_us:clock.sender_time_us(finished), due_us:due.map(|d|clock.sender_time_us(d)), outcome });
                }
            }
            // Wake on upstream budget change. Timeout exists solely for
            // revocation and test termination, never to create capture work.
            if matches!(budget.wait_timeout(Duration::from_millis(20)),Some(Change::Closed)) {
                anyhow::bail!("sender budget closed during test");
            }
        }
        Ok(())
    })();
    if let Err(e)=result {
        drop(audio);
        if let Some(receiver)=&mut remote_receiver { receiver.request_abort(); }
        eprintln!("VPP_COMPLETION synchronized={}",source.synchronized_completions());
        let _=video.try_unavailable();
        let _=handle.abort().wait_timeout(Duration::from_secs(6));
        if let Some(rx)=&rx {let _=rx.abort().wait_timeout(Duration::from_secs(6));}
        let _=native_timing.drain(|r| journal.offer(Record::Native {
            tick:r.tick, generation:r.generation, start_us:clock.sender_time_us(r.started),
            finish_us:clock.sender_time_us(r.finished), recreated:r.recreated,
            requested_bps:r.requested_bps, applied_bps:r.applied_bps,
        }));
        return Err(e);
    }
    lifecycle.audio = Some(match audio.finish() {
        Ok(summary) => summary,
        Err(error) => {
            if let Some(receiver)=&mut remote_receiver { receiver.request_abort(); }
            let _=handle.abort().wait_timeout(Duration::from_secs(6));
            return Err(error);
        }
    });
    lifecycle.completion.audio_capture = Proof::Verified;
    lifecycle.drain();
    // Once acquisition stops, no further source update may publish an offer.
    // The source still owns its BOs until the sender retires references.
    let close_result = handle.close(Cut::Captured).wait_timeout(Duration::from_secs(8))
        .context("sender close timeout").and_then(|report| Ok(report?));
    let tx_report=match close_result {
        Ok(report)=>report,
        Err(error)=>{
            lifecycle.completion.sender_end=Proof::Failed;
            if let Some(receiver)=&mut remote_receiver { receiver.request_abort(); }
            let _=video.try_unavailable();
            let _=handle.abort().wait_timeout(Duration::from_secs(6));
            if let Some(rx)=&rx {let _=rx.abort().wait_timeout(Duration::from_secs(6));}
            return Err(error);
        }
    };
    lifecycle.completion.sender_end=if tx_report.wire_end==WireEndOutcome::Acknowledged {
        Proof::Verified
    } else { Proof::Failed };
    let pool_released = source.pool_released();
    lifecycle.completion.gpu_pool=if pool_released { Proof::Verified } else { Proof::Failed };
    let rx_report=match &rx {
        Some(rx)=>Some(rx.closed().wait_timeout(Duration::from_secs(8))
            .context("receiver close timeout")??),
        None=>None,
    };
    for event in events.try_iter(){
        journal.offer(Record::Audit { event, observed_us: clock.sender_time_us(Instant::now()) });
        audit.consume(event);
    }
    // Finish the remote lifecycle before emitting potentially large traces.
    // Preserve diagnostics even if the remote process reports failure.
    let remote_result=remote_receiver.as_mut().map(|receiver|receiver.finish());
    lifecycle.completion.receiver_exit=match &remote_result {
        Some(Ok(())) => Proof::Verified,
        Some(Err(_)) => Proof::Unknown,
        None if rx_report.is_some() => Proof::Verified,
        None => Proof::Unknown,
    };
    if let Some(report)=&rx_report {
        lifecycle.completion.receiver_playout=if report.peer_drain==flestr::DrainOutcome::PlayoutComplete
            && report.wire_end==WireEndOutcome::Received { Proof::Verified } else { Proof::Failed };
    }
    let recorder_result=recorder.as_mut().map(|r|r.finish());
    if let Some(result)=&recorder_result {
        lifecycle.completion.recorder_flush=if result.is_ok() {Proof::Verified} else {Proof::Unknown};
    }
    let stats=tx_report.live_video.context("missing live stats")?;
    let r=sink.0.lock().unwrap();
    println!("MANAGED_SUMMARY attempts={attempts} published={published} no_offer={misses} pool_busy={busy} input_full={full} sampled_unique_at_least={} submitted={} admitted={} failed={} audit_dropped={} stats={stats:?}",
        audit.used.len(),audit.submitted,audit.admitted,audit.failed,events.dropped());
    if !remote {
        println!("LOOPBACK_RECEIVED received={} joins={} audio_blocks={} bytes={} nonmonotonic={}",
            r.video,r.joins,r.audio,r.bytes,r.nonmonotonic);
    } else {
        println!("ICE_RECEIVED unobservable_on_sender=true");
    }
    println!("VPP_COMPLETION synchronized={}",source.synchronized_completions());
    println!("MANAGED_ENCODER_STATUS {:?}",handle.video_encoder_status().snapshot());
    println!("MANAGED_TIMING budget_already_due={budget_late} published_after_due={publish_late}");
    let tail_deadline=Instant::now()+Duration::from_secs(3);
    native_timing.drain(|r| journal.offer_after_drain(Record::Native {
        tick:r.tick, generation:r.generation, start_us:clock.sender_time_us(r.started),
        finish_us:clock.sender_time_us(r.finished), recreated:r.recreated,
        requested_bps:r.requested_bps, applied_bps:r.applied_bps,
    }, tail_deadline))?;
    let native_dropped = native_timing.dropped();
    println!("MANAGED_NATIVE_TIMING dropped={native_dropped}");
    println!("MANAGED_CLOSE tx={tx_report:?} rx={rx_report:?}");
    ensure!(epoch.is_current(),"source epoch changed");
    ensure!(pool_released, "pool not released after managed close");
    ensure!(native_dropped==0 && audit.trace_complete(),"diagnostic timing audit incomplete");
    ensure!(events.dropped()==0 && audit.failed==0 && r.nonmonotonic==0,
        "audit loss, encoder failure or nonmonotonic receiver timestamps");
    ensure!(tx_report.wire_end==WireEndOutcome::Acknowledged
        && rx_report.as_ref().is_none_or(|r|r.wire_end==WireEndOutcome::Received),
        "wire end not accepted");
    ensure!(stats.end_exclusive==stats.retired_exclusive &&
        stats.end_exclusive==stats.picture_submissions+stats.skipped_ticks(),"tick accounting mismatch");
    ensure!(published>=10 && audit.used.len()>=MIN_UNIQUE && audit.admitted>=30,
        "insufficient managed sender coverage; not a sustained FPS gate");
    if remote {
        remote_result.context("missing SSH receiver")??;
        if let Some(result)=recorder_result { result?; }
    } else {
        ensure!(r.video>=30 && r.joins>=1 && r.audio>0,"insufficient loopback receiver coverage");
    }
    Ok(())
}
