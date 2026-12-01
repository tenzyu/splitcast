//! Scenario-owned media session; diagnostics are callers, not the runtime.
use anyhow::{Context, Result, ensure};
use crate::lifecycle::{Proof, Session};
use crate::journal::{AttemptOutcome, Journal, Record};
use crate::recorder::Recorder;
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
use std::{collections::BTreeSet, net::{UdpSocket}, path::PathBuf,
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

const TRACE_LIMIT:usize=4096;

struct Audit {
    submitted: usize,
    admitted: usize,
    used: BTreeSet<u64>,
    failed: usize,
    submissions: Vec<(u64,u64,u64)>,
    encoded: Vec<(u64,LiveEncodeOutcome,Instant)>,
    encoded_count: usize,
    gaps: Vec<flestr::LiveVideoGap>,
    gaps_dropped: usize,
}
impl Default for Audit {
    fn default() -> Self {
        Self { submitted:0, admitted:0, used:BTreeSet::new(), failed:0,
            submissions:Vec::with_capacity(TRACE_LIMIT), encoded:Vec::with_capacity(TRACE_LIMIT),
            encoded_count:0, gaps:Vec::with_capacity(TRACE_LIMIT), gaps_dropped:0 }
    }
}
impl Audit {
    fn consume(&mut self, event: LiveVideoAuditEvent) {
        match event {
            LiveVideoAuditEvent::Submitted{tick,pts_us,capture_id}=>{
                self.submitted+=1; if self.used.len()<TRACE_LIMIT { self.used.insert(capture_id); }
                if self.submissions.len()<TRACE_LIMIT { self.submissions.push((tick,pts_us,capture_id)); }
            }
            LiveVideoAuditEvent::Encoded{tick,outcome}=>{
                self.encoded_count+=1;
                self.admitted+=usize::from(matches!(outcome,LiveEncodeOutcome::Completed(VideoAdmissionStatus::Admitted{..})));
                self.failed+=usize::from(matches!(outcome,LiveEncodeOutcome::Failed));
                if self.encoded.len()<TRACE_LIMIT { self.encoded.push((tick,outcome,Instant::now())); }
            }
            LiveVideoAuditEvent::Gap(gap)=>{ if self.gaps.len()<TRACE_LIMIT { self.gaps.push(gap); } else { self.gaps_dropped+=1; } },
            _=>{}
        }
    }
    fn trace_complete(&self)->bool {
        self.gaps_dropped==0 && self.submitted==self.submissions.len() && self.encoded_count==self.encoded.len()
            && self.submitted==self.encoded_count
            && self.submissions.iter().map(|r|r.0).eq(self.encoded.iter().map(|r|r.0))
    }
}
#[test]
fn diagnostic_audit_preserves_submitted_identity_and_retirement_order() {
    let mut audit=Audit::default();
    for tick in [7,8,9] {
        audit.consume(LiveVideoAuditEvent::Submitted{tick,pts_us:tick*16666,capture_id:1});
    }
    audit.consume(LiveVideoAuditEvent::Encoded{
        tick:7,outcome:LiveEncodeOutcome::Completed(VideoAdmissionStatus::Admitted{join:true}),
    });
    audit.consume(LiveVideoAuditEvent::Encoded{
        tick:8,outcome:LiveEncodeOutcome::Completed(VideoAdmissionStatus::RecoveryPending),
    });
    assert!(!audit.trace_complete());
    audit.consume(LiveVideoAuditEvent::Encoded{tick:9,outcome:LiveEncodeOutcome::Failed});
    assert_eq!((audit.submitted,audit.admitted,audit.failed,audit.used.len()),(3,1,1,1));
    assert_eq!(audit.submissions,vec![(7,7*16666,1),(8,8*16666,1),(9,9*16666,1)]);
    assert_eq!(audit.encoded[1].1,LiveEncodeOutcome::Completed(VideoAdmissionStatus::RecoveryPending));
    assert!(audit.trace_complete());
    audit.encoded.swap(0,1);
    assert!(!audit.trace_complete());
}
#[test]
fn sender_event_trace_is_bounded() {
    let mut audit=Audit::default();
    for tick in 0..=TRACE_LIMIT as u64 {
        audit.consume(LiveVideoAuditEvent::Submitted{tick,pts_us:tick*16666,capture_id:1});
        audit.consume(LiveVideoAuditEvent::Encoded{tick,outcome:LiveEncodeOutcome::Skipped});
    }
    assert_eq!(audit.submissions.len(),TRACE_LIMIT);
    assert_eq!(audit.encoded.len(),TRACE_LIMIT);
    assert!(!audit.trace_complete());
}

struct AttemptTiming {
    tick:u64,
    started:Instant,
    finished:Instant,
    due:Option<Instant>,
    outcome:AttemptOutcome,
}
fn retain_attempt(records:&mut Vec<AttemptTiming>, record:AttemptTiming) {
    if records.len()<TRACE_LIMIT { records.push(record); }
}
#[test]
fn attempt_trace_is_bounded() {
    let mut records=Vec::with_capacity(TRACE_LIMIT);
    let now=Instant::now();
    for tick in 0..=TRACE_LIMIT as u64 {
        retain_attempt(&mut records,AttemptTiming { tick,started:now,finished:now,due:None,
            outcome:AttemptOutcome::PoolBusy });
    }
    assert_eq!(records.len(),TRACE_LIMIT);
    assert_eq!(records.last().unwrap().tick,TRACE_LIMIT as u64-1);
}

fn percentiles(mut values:Vec<u64>)->(u64,u64,u64) {
    values.sort_unstable();
    if values.is_empty(){return (0,0,0)}
    (values[(values.len()-1)/2],values[(values.len()*95).div_ceil(100)-1],*values.last().unwrap())
}
#[test]
fn diagnostic_percentiles() {
    assert_eq!(percentiles(vec![5,1,4,2,3]),(3,5,5));
    assert_eq!(percentiles(vec![]),(0,0,0));
}

#[test]
#[ignore = "requires isolated R10 game and actual Intel VAAPI; loopback only"]
fn isolated_vaapi_managed_probe() -> Result<()> {
    run_diagnostic(false)
}

#[test]
#[ignore = "requires SSH signaling, explicit native ICE binds, pinned Noise keys and isolated R10 game"]
fn isolated_vaapi_ice_probe() -> Result<()> {
    ensure!(!cfg!(debug_assertions), "ICE diagnostic requires --release");
    run_diagnostic(true)
}

/// The isolated diagnostic is a policy, not a production session.
pub fn run_diagnostic(remote:bool) -> Result<()> {
    run_diagnostic_with_stop(remote, &AtomicBool::new(false))
}

pub fn run_diagnostic_with_stop(remote:bool, stop:&AtomicBool) -> Result<()> {
    let seconds=std::env::var("ZC_MANAGED_SECONDS").unwrap_or_else(|_|"3".into()).parse::<u64>()?;
    run_diagnostic_for(remote, seconds, stop)
}

pub fn run_diagnostic_for(remote:bool, seconds:u64, stop:&AtomicBool) -> Result<()> {
    run_diagnostic_policy(remote, false, seconds, stop)
}

pub fn run_recorded_diagnostic(seconds:u64, stop:&AtomicBool) -> Result<()> {
    run_diagnostic_policy(true, true, seconds, stop)
}

fn run_diagnostic_policy(remote:bool, record:bool, seconds:u64, stop:&AtomicBool) -> Result<()> {
    ensure!(std::env::var("ZC_ISOLATED_PROBE").as_deref()==Ok("1"),"isolated test only");
    ensure!(!remote || !cfg!(debug_assertions), "ICE diagnostic requires --release");
    ensure!((3..=35).contains(&seconds),"diagnostic duration must be 3..35 seconds");
    let mut journal = Journal::open_default()?;
    let (run_id, dir) = journal.identity();
    println!("ZC_RUN_ID {run_id} sender_evidence={}", dir.display());
    let (run_id, dir) = (run_id.to_owned(), dir.to_owned());
    let mut session = Session::new(remote);
    let result = run_session(remote, record, Duration::from_secs(seconds), &mut journal, &mut session, stop);
    session.cleanup(result.is_ok());
    let evidence = journal.finish(result.is_ok(), Duration::from_secs(5));
    if let Err(ref error) = evidence { eprintln!("ZC_JOURNAL_INCOMPLETE {error:#}"); }
    let report = session.terminal(evidence.is_ok(), result.is_ok(), &run_id);
    let status = crate::journal::write_status(&dir, &report);
    if let Err(ref error) = status { eprintln!("ZC_SESSION_STATUS_INCOMPLETE {error:#}"); }
    result?;
    evidence?;
    status?;
    if remote {
        println!("VAAPI_ICE_SENDER_OK pool_released=2/2 receiver_playout_unverified=true");
    } else {
        println!("VAAPI_MANAGED_OK pool_released=2/2 loopback_only=true");
    }
    Ok(())
}

fn run_session(remote:bool, record:bool, active_duration:Duration, journal:&mut Journal, lifecycle:&mut Session, stop:&AtomicBool) -> Result<()> {
    let runtime=std::env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR")?;
    let epoch=Epoch::open(PathBuf::from(runtime).join("splitcast-zero-obs"))?;
    let display=diagnostic_display()?;
    let mut source=Source::new_vaapi(display,epoch.clone())?;
    // Manual high-capacity loopback transport isolates fixed-rate encoder
    // behavior from WAN congestion. Not a proposed deployment configuration.
    const RATE:u64=12_000_000;
    let config=VideoConfig{codec:VideoCodec::H264,backend:BackendChoice::Require(av_provider::BACKEND),
        bitrate_limit_bps:RATE,gop:GopPolicy::default()};
    let layout=VideoLayout::new(VISIBLE.0,VISIBLE.1,FrameRate::new(60,1)?)?;
    let seconds=active_duration.as_secs();
    let native_timing=Arc::new(av_provider::NativeTimingAudit::new(TRACE_LIMIT));
    source.set_native_timing_audit(native_timing.clone());
    let sink=Counter::default();
    let mut recorder=None;
    let (sender,sender_keys,rx,mut remote_receiver)=if remote {
        let ssh=ice::SshPeer::from_env()?;
        let (driver,keys,receiver)=ice::connect(&ssh, journal.identity().0, if record {0} else {4570})?;
        if record {
            recorder=Some(Recorder::start(&ssh, journal.identity().0, seconds)?);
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
            audio:AudioMode::PacedSilence(AudioConfig::pcm()),extent:SenderExtent::Live})?;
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
    let verbose=std::env::var("ZC_MANAGED_VERBOSE").as_deref()==Ok("1");
    println!("MANAGED_OPENED loopback={} rate_cap={RATE} adaptive_recreation={remote} seconds={seconds} debug_assertions={} layout={layout:?}",!remote,cfg!(debug_assertions));
    lifecycle.ready(Instant::now(), active_duration);
    let mut next_control_poll=Instant::now();
    let mut last_attempt=None;
    let (mut attempts,mut published,mut misses,mut busy,mut full)=(0,0,0,0,0);
    let mut audit=Audit::default();
    let mut vpp_times=Vec::with_capacity(TRACE_LIMIT);
    let mut request_times=Vec::with_capacity(TRACE_LIMIT);
    let mut attempt_records=Vec::with_capacity(TRACE_LIMIT);
    let (mut budget_late,mut publish_late)=(0,0);
    let result=(||->Result<()> {
        loop {
            let now=Instant::now();
            if lifecycle.poll(now, stop.load(Ordering::Relaxed)).is_some() { break; }
            if now>=next_control_poll {
                next_control_poll=now+Duration::from_millis(250);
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
                            if vpp_times.len()<TRACE_LIMIT {
                                vpp_times.push(vpp_ns);
                                request_times.push(finished.duration_since(started).as_nanos().min(u128::from(u64::MAX)) as u64);
                            }
                            publish_late+=usize::from(due.is_some_and(|d|finished>=d));
                            AttemptOutcome::Published{capture_id,generation:frame.generation,vpp_ns}
                        }
                        Update::NoOffer=>{ misses+=1; AttemptOutcome::NoOffer }
                        Update::PoolBusy=>{ busy+=1; AttemptOutcome::PoolBusy }
                        Update::InputFull=>{ full+=1; AttemptOutcome::InputFull }
                    };
                    journal.offer(Record::Attempt { tick:b.tick, start_us:clock.sender_time_us(started),
                        finish_us:clock.sender_time_us(finished), due_us:due.map(|d|clock.sender_time_us(d)), outcome });
                    retain_attempt(&mut attempt_records,AttemptTiming { tick:b.tick,started,finished,due,outcome });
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
        if let Some(receiver)=&mut remote_receiver { receiver.request_abort(); }
        eprintln!("VPP_COMPLETION synchronized={}",source.synchronized_completions());
        let _=video.try_unavailable();
        let _=handle.abort().wait_timeout(Duration::from_secs(6));
        if let Some(rx)=&rx {let _=rx.abort().wait_timeout(Duration::from_secs(6));}
        return Err(e);
    }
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
    let recorder_result=recorder.as_mut().map(|r|r.finish());
    if let Some(result)=&recorder_result {
        lifecycle.completion.recorder_flush=if result.is_ok() {Proof::Verified} else {Proof::Unknown};
    }
    let stats=tx_report.live_video.context("missing live stats")?;
    let r=sink.0.lock().unwrap();
    println!("MANAGED_SUMMARY attempts={attempts} published={published} no_offer={misses} pool_busy={busy} input_full={full} sampled_unique={} submitted={} admitted={} failed={} audit_dropped={} stats={stats:?}",
        audit.used.len(),audit.submitted,audit.admitted,audit.failed,events.dropped());
    if !remote {
        println!("LOOPBACK_RECEIVED received={} joins={} audio_blocks={} bytes={} nonmonotonic={}",
            r.video,r.joins,r.audio,r.bytes,r.nonmonotonic);
    } else {
        println!("ICE_RECEIVED unobservable_on_sender=true");
    }
    println!("VPP_COMPLETION synchronized={}",source.synchronized_completions());
    println!("MANAGED_ENCODER_STATUS {:?}",handle.video_encoder_status().snapshot());
    println!("MANAGED_TIMING vpp_p50_p95_max_ns={:?} request_p50_p95_max_ns={:?} budget_already_due={budget_late} published_after_due={publish_late}",
        percentiles(vpp_times),percentiles(request_times));
    for gap in &audit.gaps { println!("MANAGED_GAP first={} end={} reason={:?}",gap.first,gap.end,gap.reason); }
    // Observer timestamps are upper bounds, not sender retirement timestamps.
    println!("MANAGED_EVENT_TIMING submitted={} encoded={} complete={}",audit.submissions.len(),audit.encoded.len(),audit.trace_complete());
    for (tick,pts_us,capture_id) in &audit.submissions {
        println!("MANAGED_SUBMITTED tick={tick} pts_us={pts_us} capture_id={capture_id}");
    }
    for (tick,outcome,observed) in &audit.encoded {
        println!("MANAGED_ENCODED tick={tick} observed_us={} outcome={outcome:?}",clock.sender_time_us(*observed));
    }
    let attempt_dropped=attempts-attempt_records.len();
    println!("MANAGED_ATTEMPT_TIMING records={} dropped={attempt_dropped}",attempt_records.len());
    for a in &attempt_records {
        let due=a.due.map(|d|clock.sender_time_us(d));
        println!("MANAGED_ATTEMPT tick={} start_us={} finish_us={} due_us={due:?} outcome={:?}",
            a.tick,clock.sender_time_us(a.started),clock.sender_time_us(a.finished),a.outcome);
        if verbose {
            if let AttemptOutcome::Published{capture_id,generation,vpp_ns}=&a.outcome {
                println!("MANAGED_UPDATE tick={} capture_id={capture_id} generation={generation} vpp_ns={vpp_ns} sender_us={}",
                    a.tick,clock.sender_time_us(a.finished));
            }
        }
    }
    let (native_records,native_dropped)=native_timing.snapshot()?;
    println!("MANAGED_NATIVE_TIMING records={} dropped={native_dropped}",native_records.len());
    let tail_deadline=Instant::now()+Duration::from_secs(3);
    for r in native_records {
        journal.offer_after_drain(Record::Native { tick:r.tick, generation:r.generation, start_us:clock.sender_time_us(r.started),
            finish_us:clock.sender_time_us(r.finished), recreated:r.recreated, requested_bps:r.requested_bps, applied_bps:r.applied_bps }, tail_deadline);
        println!("MANAGED_NATIVE tick={} generation={} start_us={} finish_us={} callback_ns={} recreated={} requested_bps={} applied_bps={}",
            r.tick,r.generation,clock.sender_time_us(r.started),clock.sender_time_us(r.finished),
            r.finished.duration_since(r.started).as_nanos(),r.recreated,r.requested_bps,r.applied_bps);
    }
    println!("MANAGED_CLOSE tx={tx_report:?} rx={rx_report:?}");
    ensure!(epoch.is_current(),"source epoch changed");
    let pool_released = source.pool_released();
    lifecycle.completion.gpu_pool=if pool_released { Proof::Verified } else { Proof::Failed };
    ensure!(pool_released, "pool not released after managed close");
    ensure!(native_dropped==0 && attempt_dropped==0 && audit.trace_complete(),"diagnostic timing audit incomplete");
    ensure!(events.dropped()==0 && audit.failed==0 && r.nonmonotonic==0,
        "audit loss, encoder failure or nonmonotonic receiver timestamps");
    ensure!(tx_report.wire_end==WireEndOutcome::Acknowledged
        && rx_report.as_ref().is_none_or(|r|r.wire_end==WireEndOutcome::Received),
        "wire end not accepted");
    ensure!(stats.end_exclusive==stats.retired_exclusive &&
        stats.end_exclusive==stats.picture_submissions+stats.skipped_ticks(),"tick accounting mismatch");
    ensure!(published>=10 && audit.used.len()>=10 && audit.admitted>=30,
        "insufficient managed sender coverage; not a sustained FPS gate");
    if remote {
        remote_result.context("missing SSH receiver")??;
        if let Some(result)=recorder_result { result?; }
    } else {
        ensure!(r.video>=30 && r.joins>=1 && r.audio>0,"insufficient loopback receiver coverage");
    }
    Ok(())
}
