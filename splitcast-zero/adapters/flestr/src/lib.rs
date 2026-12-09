//! Experimental same-display adapter for the pinned flestr source.
//! No independent scheduler, encoder, network stack, or service.
//! Do not use for normal gameplay before physical acceptance.
use anyhow::{Result, ensure, Context};
pub mod av_provider;
use flestr::{LiveCaptureInput, SenderHandle, VideoMode};
use flestr_media::{
    AdapterPreference, BackendChoice, CaptureMetadata, ColorMetadata, CropRect,
    EncodeCaps, EncodeTarget, FenceState, FrameDesc, InputError, NativePreference,
    NativeSurfaceKind, NativeTransfer, PixelFormat, PlatformSurface, VideoBackend, VideoConfig, VideoFrame,
};
use flestr_platform::{IntelVaDisplay, VaNv12Surface};
use splitcast_zero_capture_lease::{Epoch, Frame};
use splitcast_zero_encoding::vaapi::{CODED, VISIBLE, Evidence, Nv12, Vpp};
use std::{any::Any, sync::{Arc, atomic::{AtomicBool, Ordering}}};

struct Target(Arc<IntelVaDisplay>);
impl EncodeTarget for Target {
    fn as_any(&self) -> &dyn Any { self }
    fn caps(&self) -> EncodeCaps {
        EncodeCaps {
            native: vec![NativePreference { kind: VaNv12Surface::KIND, format: PixelFormat::NV12 }],
            adapter: AdapterPreference::Require(self.0.adapter()),
            transfer: NativeTransfer::DirectOnly,
            cpu: None,
        }
    }
    fn allocator(&self, kind: NativeSurfaceKind) -> Option<&(dyn Any + Send + Sync)> {
        (kind == VaNv12Surface::KIND).then_some(&self.0)
    }
}

/// One pool allocation. The encoder's VaNv12Surface keeps this owner alive,
/// including asynchronous native readers after encoded AU completion.
struct Slot {
    display: Arc<IntelVaDisplay>,
    surface: Option<Nv12>,
    uncertain: AtomicBool,
}
impl Slot {
    fn new(display: Arc<IntelVaDisplay>) -> Result<Self> {
        let surface = unsafe { Nv12::allocate(display.handle())? };
        Ok(Self { display, surface: Some(surface), uncertain: AtomicBool::new(false) })
    }
    fn surface(&self) -> &Nv12 { self.surface.as_ref().expect("live slot") }
}
impl Drop for Slot {
    fn drop(&mut self) {
        if let Some(surface) = self.surface.take() {
            if self.uncertain.load(Ordering::Acquire) {
                // Do not reuse or destroy an allocation with unknown GPU
                // ownership. Isolated process/display termination is required.
                std::mem::forget(surface);
            } else {
                if let Err(error) = unsafe { surface.destroy(self.display.handle()) } {
                    eprintln!("VA NV12 destruction failed: {error}");
                }
            }
        }
    }
}

#[derive(Debug)]
pub enum Update {
    Published { frame: Frame, capture_id: u64, vpp_ns: u64 },
    NoOffer,
    PoolBusy,
    InputFull,
}

enum Capture {
    Ready { evidence: Evidence, capture_id: u64, frame: VideoFrame },
    NoOffer,
    PoolBusy,
}

/// One authorized R10 SOURCE epoch and a bounded NV12 pool. No RGB lease is
/// retained by flestr or by the network. On a miss, leave flestr's latest slot
/// intact. Revocation is terminal for this experimental sender session.
pub struct Source {
    // Drop VPP context before the display and the adapter's pool references.
    vpp: Vpp,
    display: Arc<IntelVaDisplay>,
    slots: Vec<Arc<Slot>>,
    epoch: Arc<Epoch>,
    previous: Option<Frame>,
    next_id: u64,
    terminal: bool,
    backend: VideoBackend,
    native_timing: Option<Arc<av_provider::NativeTimingAudit>>,
}

impl Source {
    /// Two slots initially: a retained latest frame and one candidate.
    /// A busy native reader prevents reuse; there is no extra allocation or
    /// producer backpressure when the pool is exhausted.
    pub fn new(display: Arc<IntelVaDisplay>, epoch: Arc<Epoch>) -> Result<Self> {
        Self::new_for(display, epoch, VideoBackend::QSV)
    }
    pub fn synchronized_completions(&self) -> u64 { self.vpp.synchronized_completions() }
    pub fn pool_released(&self) -> bool {
        !self.vpp.poisoned() && self.slots.iter().all(|slot| Arc::strong_count(slot) == 1 && !slot.uncertain.load(Ordering::Acquire))
    }
    pub fn new_vaapi(display: Arc<IntelVaDisplay>, epoch: Arc<Epoch>) -> Result<Self> {
        Self::new_for(display, epoch, av_provider::BACKEND)
    }
    fn new_for(display: Arc<IntelVaDisplay>, epoch: Arc<Epoch>, backend: VideoBackend) -> Result<Self> {
        ensure!(epoch.is_current(), "R10 source epoch revoked");
        let slots = (0..2).map(|_| Slot::new(display.clone()).map(Arc::new))
            .collect::<Result<Vec<_>>>()?;
        let vpp = unsafe { Vpp::new(display.handle())? };
        Ok(Self { vpp, display, slots, epoch, previous: None, next_id: 1, terminal: false, backend, native_timing: None })
    }

    /// Enable an isolated diagnostic before opening the encoder.
    pub fn set_native_timing_audit(&mut self, audit: Arc<av_provider::NativeTimingAudit>) {
        self.native_timing=Some(audit);
    }

    /// Negotiate the native provider before starting the managed sender.
    pub fn video_mode(&self, config: VideoConfig, layout: flestr::media::VideoLayout,
                      adaptive: bool) -> Result<VideoMode> {
        ensure!(config.backend == BackendChoice::Require(self.backend),
            "native R10 adapter requires explicit backend, no fallback");
        if self.backend == av_provider::BACKEND {
            return Ok(VideoMode::with_provider(config, layout,
                Arc::new(av_provider::Target(self.display.clone())),
                av_provider::provider(self.display.clone(), adaptive, self.native_timing.clone()))?);
        }
        Ok(VideoMode::BuiltIn { config, target: Arc::new(Target(self.display.clone())) })
    }

    /// Execute a single caller-supplied opportunity. deadline_ns belongs to
    /// R10 CLOCK_MONOTONIC and limits acquisition, not GPU completion or WAN.
    /// Do not call from the flestr transport worker. No periodic loop here.
    /// The caller must terminate the isolated session on Err.
    pub fn update(&mut self, input: &mut LiveCaptureInput, sender: &SenderHandle,
                  tick: u64, deadline_ns: u64) -> Result<Update> {
        if self.terminal { anyhow::bail!("source is terminal; restart isolated session"); }
        let result = self.update_inner(input, tick, deadline_ns);
        if result.is_err() || !self.epoch.is_current() {
            self.terminal = true;
            let _ = input.try_unavailable();
            let _ = sender.abort();
            // Aborting cannot retract already transmitted media. The final
            // receiver-side epoch/lifecycle contract remains an open gate.
            return result.and_then(|_| anyhow::bail!("R10 source epoch revoked"));
        }
        result
    }

    fn update_inner(&mut self, input: &mut LiveCaptureInput, tick: u64, deadline_ns: u64)
        -> Result<Update>
    {
        let (evidence, capture_id, frame) = match self.capture_one(tick, deadline_ns)? {
            Capture::Ready { evidence, capture_id, frame } => (evidence, capture_id, frame),
            Capture::NoOffer => return Ok(Update::NoOffer),
            Capture::PoolBusy => return Ok(Update::PoolBusy),
        };
        match input.try_update(frame) {
            Ok(()) => Ok(Update::Published { frame: evidence.frame, capture_id, vpp_ns: evidence.elapsed_ns }),
            Err(InputError::Full(_)) => Ok(Update::InputFull),
            Err(error) => Err(error.into()),
        }
    }

    fn capture_one(&mut self, tick: u64, deadline_ns: u64) -> Result<Capture> {
        ensure!(self.epoch.is_current(), "R10 source epoch revoked");
        // Only the source owns a strong reference when a slot is free.
        // No external Weak reference exists and no caller can acquire one.
        let Some(slot) = self.slots.iter().find(|slot| Arc::strong_count(slot) == 1 && !slot.uncertain.load(Ordering::Acquire)).cloned()
            else { return Ok(Capture::PoolBusy) };
        let Some(offer) = self.epoch.acquire_synchronized(self.previous.as_ref(), deadline_ns)?
            else { return Ok(Capture::NoOffer) };
        let evidence = match unsafe { self.vpp.convert(offer, slot.surface()) } {
            Ok(evidence) => evidence,
            Err(error) => {
                if self.vpp.poisoned() { slot.uncertain.store(true, Ordering::Release); }
                return Err(error).context("R10 VPP conversion; terminate isolated session");
            }
        };
        self.previous = Some(evidence.frame);
        ensure!(evidence.epoch_current && self.epoch.is_current(), "R10 epoch revoked during conversion");
        let capture_id = self.next_id;
        self.next_id = capture_id.checked_add(1).context("capture identity overflow")?;
        let desc = FrameDesc {
            format: PixelFormat::NV12,
            coded_width: CODED.0, coded_height: CODED.1,
            crop: CropRect { x: 0, y: 0, width: VISIBLE.0, height: VISIBLE.1 },
            color: ColorMetadata::BT709_LIMITED,
        };
        let id = slot.surface().id();
        // VPP completion was verified synchronously on this consumer thread.
        // The slot stays read-only until flestr drops the retained owner.
        let native: Box<dyn PlatformSurface> = if self.backend==av_provider::BACKEND {
            Box::new(av_provider::NativeSurface {slot,epoch:self.epoch.clone(),desc})
        } else {
            Box::new(unsafe { VaNv12Surface::retain(self.display.clone(), id, desc,
                slot, Arc::new(|| Ok(FenceState::Ready)))? })
        };
        let frame = VideoFrame::from_platform(CaptureMetadata {
            capture_id,
            // The broker's commit_ns is not sender-relative source time.
            // Preserve raw evidence separately; let upstream use arrival time.
            source_timestamp_us: None,
            declared_tick: tick,
        }, native)?;
        ensure!(self.epoch.is_current(), "R10 epoch revoked before publication");
        Ok(Capture::Ready { evidence, capture_id, frame })
    }
}

/// Compile-time API/ABI compatibility test; no GPU or network.
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_format_and_qsv_alignment() {
        assert_eq!(CODED.0 % 16, 0);
        assert_eq!(CODED.1 % 16, 0);
        assert!(CODED.0 >= VISIBLE.0 && CODED.1 >= VISIBLE.1);
        assert_eq!(VaNv12Surface::KIND.0, "flestr.vaapi.surface.nv12/v1");
    }
    /// An explicit operator-run, isolated hardware diagnostic. No network,
    /// decoded pixels, frame files, OBS, or scheduler. Opens QSV before R10
    /// reads and verifies the actual direct offer, one real AU, and lease drain.
    #[test]
    #[ignore = "requires isolated authorized R10 game and Intel QSV runtime"]
    fn isolated_qsv_probe() -> Result<()> {
        use flestr::{FrameRate, media::VideoLayout};
        use flestr_media::{
            AsyncVideoEncoder, CompletionToken, EncodeInput, EncodeKey,
            EncodeResult, EncodeTransfer, EncoderSubmission, GopPolicy,
            H264Parser, RefreshIntent, VideoCodec, VideoDirection,
            VideoPreparation, VideoTransferStats,
        };
        use std::{path::PathBuf, sync::mpsc, thread, time::Duration};

        ensure!(std::env::var("ZC_ISOLATED_PROBE").as_deref() == Ok("1"),
            "close OBS; launch a disposable osu-lazer-capture game; set ZC_ISOLATED_PROBE=1 explicitly");

        let config = VideoConfig {
            codec: VideoCodec::H264,
            backend: BackendChoice::Require(VideoBackend::QSV),
            bitrate_limit_bps: 12_000_000,
            gop: GopPolicy::default(),
        };
        let registry = flestr::video_provider_registry();
        let mut adapters = Vec::new();
        for probe in registry.probe_video_backends() {
            if probe.backend == VideoBackend::QSV && probe.codec == config.codec
                && probe.direction == VideoDirection::Encode {
                println!("QSV_DISCOVERY {probe:?}");
                if let Some(id) = probe.adapter {
                    if !adapters.contains(&id) { adapters.push(id); }
                }
            }
        }
        ensure!(adapters.len() == 1, "expected exactly one Intel QSV adapter; no R10 read attempted");
        let display = IntelVaDisplay::for_adapter(adapters[0])?;
        let layout = VideoLayout::new(VISIBLE.0, VISIBLE.1, FrameRate::new(60, 1)?)?;
        let mut encoder = registry.open_encoder_for_target(config, layout, Arc::new(Target(display.clone())))?;
        let offer = encoder.offer();
        ensure!(offer.adapter == Some(display.adapter())
            && offer.input == EncodeInput::Native(VaNv12Surface::KIND, PixelFormat::NV12)
            && offer.transfer == EncodeTransfer::Direct,
            "QSV did not negotiate direct same-display NV12");
        println!("QSV_OPENED {offer:?}");

        let runtime = std::env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR")?;
        let epoch = Epoch::open(PathBuf::from(runtime).join("splitcast-zero-obs"))?;
        let mut source = Source::new(display, epoch)?;
        let mut captured = None;
        // Bounded diagnostic retry ONLY for no grant. No retry after R or
        // GPU fault; no such loop exists in the adapter.
        for _ in 0..8 {
            match source.capture_one(0, splitcast_zero_capture_lease::now_ns() + 6_000_000)? {
                Capture::Ready { evidence, capture_id, frame } => {
                    captured = Some((evidence, capture_id, frame));
                    break;
                }
                Capture::NoOffer => thread::sleep(Duration::from_millis(20)),
                Capture::PoolBusy => anyhow::bail!("unexpected busy pool on first frame"),
            }
        }
        let (evidence, capture_id, frame) = captured.context("NO_GRANT: no GPU read; inconclusive")?;
        ensure!(source.epoch.is_current(), "source lost before encode");
        println!("R10_VPP_OK session={} generation={} capture_id={} vpp_ns={} completion=vaapi_synchronized",
            evidence.frame.session, evidence.frame.generation, capture_id, evidence.elapsed_ns);
        let (tx, rx) = mpsc::sync_channel(1);
        encoder.submit(EncoderSubmission {
            key: EncodeKey { stream_generation: 0, tick: 0 },
            pts_us: 0,
            refresh_intent: RefreshIntent::Gop,
            target_video_bps: config.bitrate_limit_bps,
            max_au_bytes_hint: None,
            frame,
        }, CompletionToken::new(move |result, evidence, _| {
            let _ = tx.send((result, evidence));
        }));
        let (result, native) = rx.recv_timeout(Duration::from_secs(5))?;
        let native = native.context("missing native QSV completion evidence")?;
        let au = match result {
            EncodeResult::Au(au) => au,
            EncodeResult::Failed(error) => return Err(error),
            _ => anyhow::bail!("QSV produced no access unit"),
        };
        ensure!(source.epoch.is_current(), "source lost during encode");
        let bytes = au.bytes.len();
        let mut parser = H264Parser::for_dimensions(VISIBLE.0, VISIBLE.1);
        let VideoPreparation::Picture(picture) = parser.prepare_access_unit(0, au.bytes)
            else { anyhow::bail!("H264 parser rejected access unit") };
        ensure!(picture.as_join().is_some(), "missing initial random-access picture");
        ensure!(native.original_inline_parameter_sets == Some(true), "missing original headers");
        encoder.begin_drain()?;
        ensure!(encoder.poll_drain()?, "encoder drain incomplete");
        let transfers = encoder.transfer_stats();
        ensure!(transfers == VideoTransferStats::default(), "unexpected encoder transfer counters: {transfers:?}");
        drop(encoder);
        ensure!(source.slots.iter().all(|slot| Arc::strong_count(slot) == 1),
            "native NV12 reader retained after encoder drain");
        println!("QSV_PROBE_OK bytes={} native={native:?} transfers={transfers:?} pool_released=2/2", bytes);
        Ok(())
    }

    #[test]
    #[ignore = "requires isolated authorized R10 game and Intel VAAPI hardware"]
    fn isolated_vaapi_persistent_probe() -> Result<()> {
        persistent_probe(false)
    }
    #[test]
    #[ignore = "requires isolated authorized R10 game and Intel VAAPI hardware"]
    fn isolated_vaapi_rate_probe() -> Result<()> {
        persistent_probe(true)
    }
    fn persistent_probe(adaptive:bool) -> Result<()> {
        use flestr::{FrameRate, media::VideoLayout};
        use flestr_media::{AsyncVideoEncoder, CompletionToken, EncodeKey,
            EncodeResult, EncoderSubmission, GopPolicy, H264Parser, RefreshIntent,
            VideoCodec, VideoPreparation};
        use std::{path::PathBuf,sync::mpsc,thread,time::{Duration,Instant}};
        ensure!(std::env::var("ZC_ISOLATED_PROBE").as_deref()==Ok("1"),"isolated test only");
        let display=diagnostic_display()?;
        let registry=if adaptive {av_provider::registry_adaptive(display.clone())?}
            else {av_provider::registry(display.clone())?};
        let config=VideoConfig{codec:VideoCodec::H264,backend:BackendChoice::Require(av_provider::BACKEND),
            bitrate_limit_bps:12_000_000,gop:GopPolicy::default()};
        let layout=VideoLayout::new(VISIBLE.0,VISIBLE.1,FrameRate::new(60,1)?)?;
        let mut encoder=registry.open_encoder_for_target(config,layout,Arc::new(av_provider::Target(display.clone())))?;
        ensure!(encoder.select_bitrate(6_000_000,[None,None])==
            if adaptive {Some(6_000_000)} else {None},"rate capability mismatch");
        println!("VAAPI_PROVIDER_OPENED {:?}",encoder.offer());
        let runtime=std::env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR")?;
        let epoch=Epoch::open(PathBuf::from(runtime).join("splitcast-zero-obs"))?;
        let mut source=Source::new_vaapi(display,epoch)?;
        let mut parser=H264Parser::for_dimensions(VISIBLE.0,VISIBLE.1);
        let mut held:Option<VideoFrame>=None;
        let (mut fresh,mut repeats,mut joins,mut bytes,mut rate_changes)=(0,0,0,0usize,0);
        let mut active_rate=config.bitrate_limit_bps;
        let start=Instant::now();
        // A bounded diagnostic only, no runtime capture scheduler.
        for tick in 0..12u64 {
            let due=start+Duration::from_nanos(tick*1_000_000_000/60);
            thread::sleep(due.saturating_duration_since(Instant::now()));
            // Inject one missed acquisition to exercise the retained image path.
            if tick!=4 {
                match source.capture_one(tick,splitcast_zero_capture_lease::now_ns()+6_000_000)? {
                    Capture::Ready{evidence,frame,..}=>{
                        println!("VAAPI_FRESH tick={tick} generation={} vpp_ns={}",evidence.frame.generation,evidence.elapsed_ns);
                        held=Some(frame);fresh+=1;
                    }
                    Capture::NoOffer|Capture::PoolBusy=>{repeats+=1;}
                }
            } else {repeats+=1;}
            let frame=held.as_ref().context("no initial grant; inconclusive")?.for_tick(tick);
            let rate=if adaptive && (4..8).contains(&tick) {6_000_000} else {config.bitrate_limit_bps};
            let changed=rate!=active_rate;
            let force=tick==0||tick==6;
            ensure!(encoder.select_bitrate(rate,[None,None])==Some(rate),"unsupported requested test rate");
            let (tx,rx)=mpsc::sync_channel(1);
            encoder.submit(EncoderSubmission{key:EncodeKey{stream_generation:0,tick},pts_us:layout.frame_rate.pts_us(tick),
                refresh_intent:if force {RefreshIntent::Gop}else{RefreshIntent::None},
                target_video_bps:rate,max_au_bytes_hint:None,frame},
                CompletionToken::new(move|r,e,_|{let _=tx.send((r,e));}));
            let (r,e)=rx.recv_timeout(Duration::from_secs(5))?;
            let au=match r {EncodeResult::Au(au)=>au,EncodeResult::Failed(err)=>return Err(err),
                _=>anyhow::bail!("missing native AU at tick {tick}")};
            let len=au.bytes.len();
            let VideoPreparation::Picture(pic)=parser.prepare_access_unit(tick,au.bytes)
                else {anyhow::bail!("parser rejected tick {tick}")};
            if force || changed {ensure!(pic.as_join().is_some(),"missing IDR at tick {tick}"); joins+=1;}
            let e=e.context("missing completion evidence")?;
            ensure!(e.requested_bitrate==rate && e.applied_bitrate==rate,"rate evidence mismatch");
            ensure!(e.rate_change.is_some()==changed,"unexpected native rate recreation");
            if changed { rate_changes+=1; active_rate=rate; }
            println!("VAAPI_AU tick={tick} bytes={len} encode_ns={} join={} rate={} rate_change={:?}",
                e.callback_latency.as_nanos(),pic.as_join().is_some(),rate,e.rate_change);
            bytes+=len;
        }
        drop(held);
        encoder.begin_drain()?;
        ensure!(encoder.poll_drain()?,"encoder drain incomplete");
        drop(encoder);
        ensure!(source.slots.iter().all(|s|Arc::strong_count(s)==1 && !s.uncertain.load(Ordering::Acquire)),
            "NV12 pool not released");
        ensure!(fresh>=2 && repeats>=1 && joins==if adaptive {4} else {2},"insufficient diagnostic coverage");
        ensure!(rate_changes==if adaptive {2} else {0},"unexpected rate changes");
        let marker=if adaptive {"VAAPI_RATE_OK"} else {"VAAPI_PERSISTENT_OK"};
        println!("{marker} frames=12 fresh={fresh} repeated={repeats} requested_idrs={joins} rate_changes={rate_changes} bytes={bytes} pool_released=2/2");
        Ok(())
    }

}

/// Resolve the explicitly selected Intel render node for hardware diagnostics.
pub fn diagnostic_display() -> Result<Arc<IntelVaDisplay>> {
    use flestr_media::AdapterId;
        let node=std::env::var("ZC_DRM_RENDER_NODE").unwrap_or_else(|_|"renderD128".into());
        ensure!(node.starts_with("renderD") && node[7..].chars().all(|c|c.is_ascii_digit()),"invalid DRM node");
        let pci=std::fs::canonicalize(format!("/sys/class/drm/{node}/device"))?;
        let bdf=pci.file_name().and_then(|s|s.to_str()).context("PCI BDF")?;
        let parts=bdf.split([':', '.']).map(|s|u32::from_str_radix(s,16)).collect::<std::result::Result<Vec<_>,_>>()?;
        ensure!(parts.len()==4,"invalid BDF");
        let mut value=[0;16];
        for (part,chunk) in parts.into_iter().zip(value.chunks_exact_mut(4)) {chunk.copy_from_slice(&part.to_le_bytes());}
        IntelVaDisplay::for_adapter(AdapterId{namespace:"pci-bdf",value})
}
