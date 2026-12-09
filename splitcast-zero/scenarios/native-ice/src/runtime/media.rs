//! The native hot path. It is not a reconciliation scheduler.
//! Upstream Flestr owns tick admission and transport; no frame-triggered render.
use super::*;
use crate::journal::Summary;
use splitcast_zero_reactive::{Readiness, Error};
use flestr::{CaptureClock, LiveCaptureInput, LiveVideoAudit, StatusWatch,
    media::VideoTickBudget};

pub(super) struct Live {
    pub handle: SenderHandle,
    clock: Option<CaptureClock>,
    start_deadline: Instant,
    layout: VideoLayout,
    video: LiveCaptureInput,
    budget: StatusWatch<Option<VideoTickBudget>>,
    events: LiveVideoAudit,
    audit: Audit,
    last_attempt: Option<u64>,
    attempts: usize,
    published: usize,
    misses: usize,
    busy: usize,
    full: usize,
    budget_late: usize,
    publish_late: usize,
}

impl Live {
    pub fn start(facts: &Facts, source: &SourceHost, (driver, keys): (Driver, PeerKeys)) -> Result<Self> {
        if facts.stop.load(Ordering::Relaxed) {
            facts.session.borrow_mut().cancel_startup();
            anyhow::bail!("operator stopped before sender startup");
        }
        let remote = facts.remote();
        let config = VideoConfig { codec: VideoCodec::H264,
            backend: BackendChoice::Require(av_provider::BACKEND),
            bitrate_limit_bps: RATE, gop: GopPolicy::default() };
        let layout = VideoLayout::new(VISIBLE.0, VISIBLE.1, FrameRate::new(60,1)?)?;
        let transport = SenderConfig::default()
            .with_video_bitrate_limit(VideoBitRateLimit::from_bps(RATE)?);
        let transport = if remote { transport } else { transport
            .with_sender_pacer_rate(Control::Manual(BitRate::from_bps(100_000_000)?))
            .with_sender_playout_deadline(Control::Manual(PlayoutDeadline::from_micros(250_000)?)) };
        let video_mode = source.source.borrow().as_ref().context("source retired")?
            .video_mode(config, layout, remote)?;
        let (parts, events) = SenderHandle::spawn_live_audited(driver, keys, transport,
            SenderMedia { layout, video: video_mode,
                audio: AudioMode::ClockedPcm { wire: AudioConfig::pcm().channels(2),
                    device_hz: std::num::NonZeroU32::new(crate::audio::HZ).unwrap() },
                extent: SenderExtent::Live })?;
        let LiveCaptureParts { handle, video, .. } = parts;
        let budget = handle.video_tick_budget();
        // Retain the spawned worker before waiting for readiness. Even a
        // failed handshake has a live owner and must resolve its close receipt.
        Ok(Self { handle, clock: None,
            start_deadline: Instant::now() + Duration::from_secs(if remote {12} else {6}),
            layout, video, budget, events, audit: Audit::default(),
            last_attempt: None, attempts: 0, published: 0, misses: 0, busy: 0, full: 0,
            budget_late: 0, publish_late: 0 })
    }

    pub fn clock(&self) -> splitcast_zero_reactive::Result<&CaptureClock> {
        self.clock.as_ref().ok_or_else(|| Error::new("sender is not ready"))
    }
    pub fn ready(&mut self, facts: &Facts) -> Result<Readiness> {
        if self.clock.is_some() { return Ok(Readiness::Ready); }
        ensure!(!facts.stop.load(Ordering::Relaxed), "sender startup cancelled");
        match self.handle.started().try_get() {
            Some(Ok(clock)) => { self.clock = Some(clock); Ok(Readiness::Ready) }
            Some(Err(e)) => Err(e.into()),
            None if Instant::now() >= self.start_deadline => anyhow::bail!("sender startup deadline"),
            None => Ok(Readiness::Pending),
        }
    }

    fn audit_events(&mut self, journal: &mut Journal, clock: &CaptureClock, detailed: bool) {
        for event in self.events.try_iter() {
            if detailed { journal.offer(Record::Audit { event, observed_us: clock.sender_time_us(Instant::now()) }); }
            self.audit.consume(event);
        }
    }

    fn native_events(&self, source: &SourceHost, journal: &mut Journal, clock: &CaptureClock, tail: bool) -> Result<()> {
        let Some(timing) = &source.timing else { return Ok(()); };
        let deadline = tail.then(|| Instant::now() + Duration::from_secs(3));
        timing.drain(|r| {
            let record = Record::Native { tick:r.tick, generation:r.generation,
                start_us:clock.sender_time_us(r.started), finish_us:clock.sender_time_us(r.finished),
                recreated:r.recreated, requested_bps:r.requested_bps, applied_bps:r.applied_bps };
            if let Some(deadline) = deadline { journal.offer_after_drain(record, deadline); }
            else { journal.offer(record); }
        })?;
        Ok(())
    }

    fn summary(&self, clock: &CaptureClock, source: &Source, terminal: bool) -> Record {
        Record::Summary(Summary {
            observed_us: clock.sender_time_us(Instant::now()), terminal,
            attempts: self.attempts as u64, published: self.published as u64,
            no_offer: self.misses as u64, pool_busy: self.busy as u64,
            input_full: self.full as u64, submitted: self.audit.submitted as u64,
            encoded: self.audit.encoded as u64, admitted: self.audit.admitted as u64,
            failed: self.audit.failed as u64, gaps: self.audit.gaps as u64,
            audit_dropped: self.events.dropped() as u64,
            synchronized: source.synchronized_completions(),
        })
    }

    pub fn drive(&mut self, facts: &Facts, source_host: &SourceHost, link: &mut LinkInner,
        journal: &mut Journal, epoch: &Epoch, audio: &mut crate::audio::AudioCapture,
        mut recorder: Option<&mut Recorder>, mut production: Option<&mut Production>) -> Result<()> {
        let clock = self.clock()?.clone();
        let mut source = source_host.source.borrow_mut();
        let source = source.as_mut().context("source retired")?;
        println!("MANAGED_OPENED loopback={} rate_cap={RATE} adaptive_recreation={} seconds={} debug_assertions={} layout={:?}",
            !facts.remote(), facts.remote(), facts.budget.seconds, cfg!(debug_assertions), self.layout);
        facts.session.borrow_mut().ready(Instant::now(), Duration::from_secs(facts.budget.seconds));
        let detailed = facts.budget.profile.detailed();
        let mut next_control_poll = Instant::now();
        let mut next_summary = next_control_poll;
        loop {
            let now = Instant::now();
            if facts.session.borrow_mut().poll(now, facts.stop.load(Ordering::Relaxed)).is_some() { break; }
            if now >= next_control_poll {
                next_control_poll = now + Duration::from_millis(250);
                audio.check()?;
                if facts.session.borrow().completion.production_flush != Proof::Failed {
                    if let Some(p) = production.as_mut() {
                        if let Err(error) = p.poll() {
                            facts.session.borrow_mut().completion.production_flush = Proof::Failed;
                            facts.fail("production", error);
                        }
                    }
                }
                if let Some(recorder) = recorder.as_mut() {
                    if let Some(status) = recorder.poll_exit()? {
                        facts.session.borrow_mut().completion.recorder_flush = Proof::Failed;
                        anyhow::bail!("recorder exited before source seal: {status}");
                    }
                }
                link.poll(facts)?;
            }
            ensure!(epoch.is_current(), "source epoch revoked");
            self.audit_events(journal, &clock, detailed);
            if detailed { self.native_events(source_host, journal, &clock, false)?; }
            else if now >= next_summary {
                journal.offer(self.summary(&clock, source, false));
                next_summary = now + Duration::from_secs(1);
            }
            let state = self.budget.snapshot_and_update();
            if let Some(b) = *state {
                // One attempt per observed eligible upstream tick; no catch-up.
                if b.byte_allowance > 0 && !b.recovery_deferred
                    && self.last_attempt.is_none_or(|t| b.tick > t) {
                    self.last_attempt = Some(b.tick);
                    self.attempts += 1;
                    let diagnostic = detailed.then(|| (Instant::now(), clock.video_due(b.tick)));
                    if let Some((started, due)) = diagnostic {
                        self.budget_late += usize::from(due.is_some_and(|d| started >= d));
                    }
                    let update = source.update(&mut self.video, &self.handle, b.tick, now_ns()+6_000_000)?;
                    let finished = detailed.then(Instant::now);
                    let outcome = match update {
                        Update::Published { frame, capture_id, vpp_ns } => {
                            self.published += 1;
                            if let (Some((_, due)), Some(finished)) = (diagnostic, finished) {
                                self.publish_late += usize::from(due.is_some_and(|d| finished >= d));
                            }
                            AttemptOutcome::Published { capture_id, generation:frame.generation, vpp_ns }
                        }
                        Update::NoOffer => { self.misses += 1; AttemptOutcome::NoOffer }
                        Update::PoolBusy => { self.busy += 1; AttemptOutcome::PoolBusy }
                        Update::InputFull => { self.full += 1; AttemptOutcome::InputFull }
                    };
                    if let (Some((started, due)), Some(finished)) = (diagnostic, finished) {
                        journal.offer(Record::Attempt { tick:b.tick, start_us:clock.sender_time_us(started),
                            finish_us:clock.sender_time_us(finished), due_us:due.map(|d| clock.sender_time_us(d)), outcome });
                    }
                }
            }
            if matches!(self.budget.wait_timeout(Duration::from_millis(20)), Some(Change::Closed)) {
                anyhow::bail!("sender budget closed during test");
            }
        }
        Ok(())
    }

    fn abort(&mut self, facts: &Facts, link: &mut LinkInner, source: &SourceHost, journal: &mut Journal) -> Result<()> {
        link.request_abort();
        let _ = self.video.try_unavailable();
        // Upstream CloseReceipt resolves only after worker join/socket release,
        // including the error result. Timeout is not a completion proof.
        match self.handle.abort().wait_timeout(Duration::from_secs(6)) {
            Some(Ok(_)) => {},
            Some(Err(e)) => facts.fail("media", e),
            None => anyhow::bail!("sender worker join unconfirmed"),
        }
        if let Some(clock) = &self.clock {
            let _ = self.native_events(source, journal, clock, false);
        }
        Ok(())
    }

    /// Domain-specific close protocol. Runtime decides *when* to invoke it,
    /// but only Flestr can certify sender completion.
    pub fn retire(&mut self, facts: &Facts, source: &SourceHost, link: &mut LinkInner,
        journal: &mut Journal, epoch: &Epoch) -> Result<()> {
        if !facts.graceful.get() {
            return self.abort(facts, link, source, journal);
        }
        let clock = self.clock()?.clone();
        facts.session.borrow_mut().drain();
        let close = self.handle.close(Cut::Captured).wait_timeout(Duration::from_secs(8))
            .context("sender close timeout").and_then(|report| Ok(report?));
        let report = match close {
            Ok(report) => report,
            Err(e) => {
                facts.session.borrow_mut().completion.sender_end = Proof::Failed;
                facts.fail("media", e);
                facts.graceful.set(false);
                return self.abort(facts, link, source, journal);
            }
        };
        let pool_released = source.source.borrow().as_ref().is_some_and(Source::pool_released);
        {
            let mut s = facts.session.borrow_mut();
            s.completion.sender_end = if report.wire_end == WireEndOutcome::Acknowledged { Proof::Verified } else { Proof::Failed };
            s.completion.gpu_pool = if pool_released { Proof::Verified } else { Proof::Failed };
        }
        // Native worker retired; capture admission stays sealed. The receiver
        // and recorder retire independently afterwards.
        let result = (|| -> Result<()> {
            self.audit_events(journal, &clock, facts.budget.profile.detailed());
            let stats = report.live_video.as_ref().context("missing live stats")?;
            println!("MANAGED_SUMMARY attempts={} published={} no_offer={} pool_busy={} input_full={} sampled_unique_at_least={} submitted={} admitted={} failed={} audit_dropped={} stats={stats:?}",
                self.attempts,self.published,self.misses,self.busy,self.full,self.audit.used.len(),
                self.audit.submitted,self.audit.admitted,self.audit.failed,self.events.dropped());
            println!("VPP_COMPLETION synchronized={}",
                source.source.borrow().as_ref().context("source retired")?.synchronized_completions());
            println!("MANAGED_ENCODER_STATUS {:?}",self.handle.video_encoder_status().snapshot());
            println!("MANAGED_TIMING budget_already_due={} published_after_due={}",self.budget_late,self.publish_late);
            self.native_events(source, journal, &clock, true)?;
            let native_dropped = source.timing.as_ref().map_or(0, |t| t.dropped());
            if !facts.budget.profile.detailed() {
                let owned = source.source.borrow();
                journal.offer_after_drain(self.summary(&clock, owned.as_ref().context("source retired")?, true),
                    Instant::now() + Duration::from_secs(3));
            }
            println!("MANAGED_NATIVE_TIMING dropped={native_dropped}");
            println!("MANAGED_CLOSE tx={report:?}");
            ensure!(epoch.is_current(), "source epoch changed");
            ensure!(pool_released, "pool not released after managed close");
            ensure!(native_dropped==0 && self.audit.trace_complete(),"diagnostic timing audit incomplete");
            ensure!(self.events.dropped()==0 && self.audit.failed==0,"audit loss or encoder failure");
            ensure!(report.wire_end==WireEndOutcome::Acknowledged, "sender wire end not accepted");
            ensure!(stats.end_exclusive==stats.retired_exclusive &&
                stats.end_exclusive==stats.picture_submissions+stats.skipped_ticks(),"tick accounting mismatch");
            ensure!(self.published>=10 && self.audit.used.len()>=MIN_UNIQUE && self.audit.admitted>=30,
                "insufficient managed sender coverage; not a sustained FPS gate");
            Ok(())
        })();
        if let Err(e) = result { facts.fail("media", e); }
        Ok(())
    }
}
