//! Real managed sender/receiver loopback. No public listener, disk media,
//! external peer, or independent capture cadence. Diagnostic only.
use super::*;
use flestr::{
    AudioConfig, AudioMode, Change, Control, Cut, FrameRate, LiveCaptureParts,
    LiveVideoAuditEvent, LiveEncodeOutcome, MediaReceivePolicy, PeerKeys, PlayoutDeadline,
    ReceiverConfig, ReceiverHandle, SenderConfig, SenderExtent, SenderMedia, WireEndOutcome,
    media::{Admission, MediaInput, MediaSink, VideoLayout, VideoAdmissionStatus},
    net::{Driver, KeyPair, DEFAULT_BUFFER_BYTES},
    parameters::{BitRate, VideoBitRateLimit},
};
use flestr_media::{GopPolicy, VideoCodec};
use std::{collections::BTreeSet, net::UdpSocket, path::PathBuf,
    sync::Mutex, time::{Duration, Instant}};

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

#[derive(Default)]
struct Audit {
    submitted: usize,
    admitted: usize,
    used: BTreeSet<u64>,
    failed: usize,
    gaps: Vec<flestr::LiveVideoGap>,
}
impl Audit {
    fn consume(&mut self, event: LiveVideoAuditEvent) {
        match event {
            LiveVideoAuditEvent::Submitted{capture_id,..}=>{
                self.submitted+=1; self.used.insert(capture_id);
            }
            LiveVideoAuditEvent::Encoded{outcome:LiveEncodeOutcome::Completed(VideoAdmissionStatus::Admitted{..}),..}=>{
                self.admitted+=1;
            }
            LiveVideoAuditEvent::Encoded{outcome:LiveEncodeOutcome::Failed,..}=>self.failed+=1,
            LiveVideoAuditEvent::Gap(gap)=>self.gaps.push(gap),
            _=>{}
        }
    }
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
    ensure!(std::env::var("ZC_ISOLATED_PROBE").as_deref()==Ok("1"),"isolated test only");
    let runtime=std::env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR")?;
    let epoch=Epoch::open(PathBuf::from(runtime).join("splitcast-zero-obs"))?;
    let display=diagnostic_display()?;
    let registry=av_provider::registry(display.clone())?;
    let mut source=Source::new_vaapi(display,epoch.clone())?;
    // Manual high-capacity loopback transport isolates fixed-rate encoder
    // behavior from WAN congestion. Not a proposed deployment configuration.
    const RATE:u64=12_000_000;
    let config=VideoConfig{codec:VideoCodec::H264,backend:BackendChoice::Require(av_provider::BACKEND),
        bitrate_limit_bps:RATE,gop:GopPolicy::default()};
    let layout=VideoLayout::new(VISIBLE.0,VISIBLE.1,FrameRate::new(60,1)?)?;
    let tx=UdpSocket::bind("127.0.0.1:0")?;
    let rx=UdpSocket::bind("127.0.0.1:0")?;
    let (tx_addr,rx_addr)=(tx.local_addr()?,rx.local_addr()?);
    let (tx_key,rx_key)=(KeyPair::generate()?,KeyPair::generate()?);
    let sender=Driver::from_socket(tx,rx_addr,DEFAULT_BUFFER_BYTES)?;
    let receiver=Driver::from_socket(rx,tx_addr,DEFAULT_BUFFER_BYTES)?;
    let receiver_keys=PeerKeys::new(rx_key.private,tx_key.public);
    let sender_keys=PeerKeys::new(tx_key.private,rx_key.public);
    let sink=Counter::default();
    let rx=ReceiverHandle::spawn(receiver,receiver_keys,ReceiverConfig::default(),
        MediaReceivePolicy::compressed(),sink.clone(),None)?;
    let transport=SenderConfig::default()
        .with_sender_pacer_rate(Control::Manual(BitRate::from_bps(100_000_000)?))
        .with_sender_playout_deadline(Control::Manual(PlayoutDeadline::from_micros(250_000)?))
        .with_video_bitrate_limit(VideoBitRateLimit::from_bps(RATE)?);
    let (parts,events)=SenderHandle::spawn_live_capture_audited_with_registry(sender,sender_keys,
        transport,SenderMedia{layout,video:source.video_mode(config)?,
            audio:AudioMode::PacedSilence(AudioConfig::pcm()),extent:SenderExtent::Live},registry)?;
    let LiveCaptureParts{handle,mut video,..}=parts;
    let mut budget=handle.video_tick_budget();
    let clock=handle.started().wait_timeout(Duration::from_secs(6)).context("sender start timeout")??;
    let seconds=std::env::var("ZC_MANAGED_SECONDS").unwrap_or_else(|_|"3".into()).parse::<u64>()?;
    ensure!((3..=30).contains(&seconds),"diagnostic duration must be 3..30 seconds");
    let verbose=std::env::var("ZC_MANAGED_VERBOSE").as_deref()==Ok("1");
    println!("MANAGED_OPENED loopback=true fixed_rate={RATE} seconds={seconds} debug_assertions={} layout={layout:?}",cfg!(debug_assertions));
    let end=Instant::now()+Duration::from_secs(seconds);
    let mut last_attempt=None;
    let (mut attempts,mut published,mut misses,mut busy,mut full)=(0,0,0,0,0);
    let mut audit=Audit::default();
    let mut vpp_times=Vec::new();
    let mut request_times=Vec::new();
    let (mut budget_late,mut publish_late)=(0,0);
    let result=(||->Result<()> {
        loop {
            if Instant::now()>=end { break; }
            ensure!(epoch.is_current(),"source epoch revoked");
            for event in events.try_iter() { audit.consume(event); }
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
                    match source.update(&mut video,&handle,b.tick,
                        splitcast_zero_encoding::now_ns()+6_000_000)? {
                        Update::Published{frame,capture_id,vpp_ns}=>{
                            published+=1;
                            let finished=Instant::now();
                            vpp_times.push(vpp_ns);
                            request_times.push(finished.duration_since(started).as_nanos().min(u128::from(u64::MAX)) as u64);
                            publish_late+=usize::from(due.is_some_and(|d|finished>=d));
                            if verbose { println!("MANAGED_UPDATE tick={} capture_id={capture_id} generation={} vpp_ns={vpp_ns} sender_us={}",
                                b.tick,frame.generation,clock.sender_time_us(finished)); }
                        }
                        Update::NoOffer=>misses+=1,
                        Update::PoolBusy=>busy+=1,
                        Update::InputFull=>full+=1,
                    }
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
        let _=video.try_unavailable();
        let _=handle.abort().wait_timeout(Duration::from_secs(6));
        let _=rx.abort().wait_timeout(Duration::from_secs(6));
        return Err(e);
    }
    let tx_report=handle.close(Cut::Captured).wait_timeout(Duration::from_secs(8))
        .context("sender close timeout")??;
    let rx_report=rx.closed().wait_timeout(Duration::from_secs(8))
        .context("receiver close timeout")??;
    for event in events.try_iter(){ audit.consume(event); }
    let stats=tx_report.live_video.context("missing live stats")?;
    let r=sink.0.lock().unwrap();
    println!("MANAGED_SUMMARY attempts={attempts} published={published} no_offer={misses} pool_busy={busy} input_full={full} sampled_unique={} submitted={} admitted={} failed={} received={} joins={} audio_blocks={} bytes={} nonmonotonic={} audit_dropped={} stats={stats:?}",
        audit.used.len(),audit.submitted,audit.admitted,audit.failed,r.video,r.joins,r.audio,r.bytes,r.nonmonotonic,events.dropped());
    println!("MANAGED_TIMING vpp_p50_p95_max_ns={:?} request_p50_p95_max_ns={:?} budget_already_due={budget_late} published_after_due={publish_late}",
        percentiles(vpp_times),percentiles(request_times));
    for gap in &audit.gaps { println!("MANAGED_GAP first={} end={} reason={:?}",gap.first,gap.end,gap.reason); }
    println!("MANAGED_CLOSE tx={tx_report:?} rx={rx_report:?}");
    ensure!(epoch.is_current(),"source epoch changed");
    ensure!(source.slots.iter().all(|s|Arc::strong_count(s)==1 && !s.uncertain.load(Ordering::Acquire)),
        "pool not released after managed close");
    ensure!(events.dropped()==0 && audit.failed==0 && r.nonmonotonic==0,
        "audit loss, encoder failure or nonmonotonic receiver timestamps");
    ensure!(tx_report.wire_end==WireEndOutcome::Acknowledged && rx_report.wire_end==WireEndOutcome::Received,
        "wire end not accepted");
    ensure!(stats.end_exclusive==stats.retired_exclusive &&
        stats.end_exclusive==stats.picture_submissions+stats.skipped_ticks(),"tick accounting mismatch");
    ensure!(published>=10 && audit.used.len()>=10 && r.video>=30 && r.joins>=1 && r.audio>0,
        "insufficient managed loopback coverage; not a sustained FPS gate");
    println!("VAAPI_MANAGED_OK pool_released=2/2 loopback_only=true");
    Ok(())
}
