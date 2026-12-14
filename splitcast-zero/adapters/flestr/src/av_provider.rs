//! Native VAAPI physical integration candidate. The existing flestr worker
//! owns scheduling and completion. No additional queue or worker is created.
use super::DisplayOwner;
use splitcast_zero_encoding::pool::ReadSlot;
use anyhow::{Context, Result, ensure, bail};
use flestr::media::VideoLayout;
use flestr_media::{
    AdapterId, AdapterPreference, AsyncVideoEncoder, BackendProbeResult, BackendStatus,
    CompletionToken, EncodeCaps, EncodeInput, EncodeOffer, EncodeResult, EncodeTarget,
    EncodeTransfer, EncodedAu, EncoderOpen, EncoderSubmission, EncoderTimestamps,
    FenceState, FrameDesc, NativeEncodeEvidence, NativeRateAction, NativeRateChange, NativePreference, NativeSurfaceKind,
    NativeTransfer, PixelFormat, PlatformSurface, RawAccessUnit, RefreshIntent,
    VideoBackend, VideoCodec, VideoConfig, VideoDirection, VideoProvider,
};
use flestr_platform::IntelVaDisplay;
use splitcast_zero_capture_lease::Epoch;
use splitcast_zero_encoding::vaapi::{CODED, VISIBLE};
use std::{any::Any, ffi::{c_int,c_void}, num::NonZeroUsize, ptr, sync::{Arc, Mutex, atomic::{AtomicUsize, Ordering}}, time::Instant};

#[cfg(test)]
use flestr_media::VideoProviderRegistry;

pub const BACKEND: VideoBackend = VideoBackend("splitcast-zero.vaapi");
const KIND: NativeSurfaceKind = NativeSurfaceKind("splitcast-zero.vaapi.nv12/v1");

pub(super) struct NativeSurface {
    pub(super) slot: ReadSlot<DisplayOwner>,
    pub(super) epoch: Arc<Epoch>,
    pub(super) desc: FrameDesc,
}
impl PlatformSurface for NativeSurface {
    fn as_any(&self) -> &dyn Any { self }
    fn kind(&self) -> NativeSurfaceKind { KIND }
    fn desc(&self) -> &FrameDesc { &self.desc }
    fn adapter(&self) -> Option<AdapterId> { Some(self.slot.display().display().adapter()) }
    fn retained_bytes(&self) -> NonZeroUsize {
        NonZeroUsize::new(self.slot.surface().allocation_bytes()).expect("validated VA allocation")
    }
    fn poll_acquire(&self) -> Result<FenceState> {
        ensure!(self.epoch.is_current() && !self.slot.uncertain(),
            "revoked or uncertain NV12 surface");
        Ok(FenceState::Ready)
    }
}

pub(super) struct Target(pub Arc<IntelVaDisplay>);
impl EncodeTarget for Target {
    fn as_any(&self) -> &dyn Any { self }
    fn caps(&self) -> EncodeCaps {
        EncodeCaps {
            native: vec![NativePreference { kind: KIND, format: PixelFormat::NV12 }],
            adapter: AdapterPreference::Require(self.0.adapter()),
            transfer: NativeTransfer::DirectOnly, cpu: None,
        }
    }
    fn allocator(&self, kind: NativeSurfaceKind) -> Option<&(dyn Any + Send + Sync)> {
        (kind == KIND).then_some(&self.0)
    }
}

/// Bounded diagnostic record; owns no media or GPU resource.
#[derive(Clone, Copy, Debug)]
pub struct NativeTiming {
    pub tick: u64,
    pub generation: u64,
    pub started: Instant,
    pub finished: Instant,
    pub recreated: bool,
    pub requested_bps: u64,
    pub applied_bps: u64,
}

pub struct NativeTimingAudit {
    tx: std::sync::mpsc::SyncSender<NativeTiming>,
    rx: Mutex<std::sync::mpsc::Receiver<NativeTiming>>,
    dropped: AtomicUsize,
}
impl NativeTimingAudit {
    pub fn new(capacity: usize) -> Self {
        let (tx, rx) = std::sync::mpsc::sync_channel(capacity);
        Self { tx, rx: Mutex::new(rx), dropped: AtomicUsize::new(0) }
    }

    fn record(&self, timing: NativeTiming) {
        // The encoder never waits for the observer or storage.
        if self.tx.try_send(timing).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Drain a bounded batch, without holding a lock on the producer.
    pub fn drain(&self, mut consume: impl FnMut(NativeTiming)) -> Result<()> {
        let rx = self.rx.lock().map_err(|_| anyhow::anyhow!("native timing receiver poisoned"))?;
        for timing in rx.try_iter().take(1024) { consume(timing); }
        Ok(())
    }

    pub fn dropped(&self) -> usize { self.dropped.load(Ordering::Relaxed) }
}

pub(super) fn provider(display: Arc<IntelVaDisplay>, adaptive: bool,
                       audit: Option<Arc<NativeTimingAudit>>) -> Arc<dyn VideoProvider> {
    Arc::new(Provider(display, adaptive, audit))
}

#[cfg(test)]
pub fn registry(display: Arc<IntelVaDisplay>) -> Result<Arc<VideoProviderRegistry>> {
    Ok(Arc::new(VideoProviderRegistry::new(vec![provider(display, false, None)])?))
}

#[cfg(test)]
pub fn registry_adaptive(display: Arc<IntelVaDisplay>) -> Result<Arc<VideoProviderRegistry>> {
    Ok(Arc::new(VideoProviderRegistry::new(vec![provider(display, true, None)])?))
}

struct Provider(Arc<IntelVaDisplay>, bool, Option<Arc<NativeTimingAudit>>);
impl VideoProvider for Provider {
    fn backend(&self) -> VideoBackend { BACKEND }
    fn probe(&self) -> Vec<BackendProbeResult> {
        let stage = if unsafe { zc_av_available() } == 1 {
            BackendStatus::RuntimeLoaded
        } else { BackendStatus::Failed("h264_vaapi unavailable".into()) };
        vec![BackendProbeResult { backend: BACKEND, direction: VideoDirection::Encode,
            codec: VideoCodec::H264, adapter: Some(self.0.adapter()),
            stages: vec![BackendStatus::Compiled, stage], runtime_description: None }]
    }
    fn opens_unadvertised_encoders(&self) -> bool { true }
    fn encode_offers(&self, config: &VideoConfig, layout: VideoLayout) -> Vec<EncodeOffer> {
        if config.codec != VideoCodec::H264
            || (layout.width.get(),layout.height.get()) != VISIBLE
            || u64::from(layout.frame_rate.numerator()) != 60*u64::from(layout.frame_rate.denominator())
            || config.bitrate_limit_bps == 0 || config.bitrate_limit_bps > i64::MAX as u64
        { return Vec::new(); }
        vec![EncodeOffer { provider_id: BACKEND, codec: VideoCodec::H264,
            adapter: Some(self.0.adapter()), input: EncodeInput::Native(KIND,PixelFormat::NV12),
            transfer: EncodeTransfer::Direct }]
    }
    fn open_encoder_for_target(&self, request: EncoderOpen) -> Result<Box<dyn AsyncVideoEncoder>> {
        ensure!(self.encode_offers(&request.config,request.layout).contains(&request.selected),
            "unsupported VAAPI offer");
        let display = request.target.allocator(KIND)
            .and_then(|a| a.downcast_ref::<Arc<IntelVaDisplay>>())
            .context("missing typed VA display")?;
        ensure!(Arc::ptr_eq(display,&self.0), "VA display mismatch");
        let rate = request.config.bitrate_limit_bps;
        let gop = request.config.gop.max_frames.map_or(60, |g| g.get());
        let gop=c_int::try_from(gop)?;
        let raw=open_codec(display,rate,gop)?;
        Ok(Box::new(Encoder { raw, display:display.clone(), rate, rate_limit:rate,
            gop, adaptive:self.1, generation:None, force:true, audit:self.2.clone() }))
    }
}

#[repr(C)]
struct Packet { packet:*mut c_void, data:*const u8, size:usize, pts:i64, dts:i64 }
impl Packet {
    fn new() -> Self { Self { packet:ptr::null_mut(),data:ptr::null(),size:0,pts:0,dts:0 } }
}
impl Drop for Packet {
    fn drop(&mut self) { unsafe { zc_av_packet_free(self) } }
}
unsafe extern "C" {
    fn zc_av_available() -> c_int;
    fn zc_av_open_persistent(d:*mut c_void,w:c_int,h:c_int,cw:c_int,ch:c_int,
        rate:i64,gop:c_int,out:*mut *mut c_void)->c_int;
    fn zc_av_picture(e:*mut c_void,id:u32,pts:i64,force:c_int,p:*mut Packet)->c_int;
    fn zc_av_packet_free(p:*mut Packet);
    fn zc_av_close(e:*mut c_void);
    fn vaSyncSurface(d:*mut c_void,id:u32)->c_int;
}

fn open_codec(display:&IntelVaDisplay,rate:u64,gop:c_int)->Result<*mut c_void> {
    let mut raw=ptr::null_mut();
    let r=unsafe { zc_av_open_persistent(display.handle(),VISIBLE.0 as c_int,VISIBLE.1 as c_int,
        CODED.0 as c_int,CODED.1 as c_int,i64::try_from(rate)?,gop,&mut raw) };
    ensure!(r==0 && !raw.is_null(),"persistent h264_vaapi open: {r}");
    Ok(raw)
}

/// Only pick actual offered plans. Prefer the current native rate if it is
/// one of the valid alternatives; do not create an extra adaptation policy.
fn choose_rate(current:u64,limit:u64,requested:u64,fallback:[Option<u64>;2])->Option<u64> {
    let mut candidates=std::iter::once(requested).chain(fallback.into_iter().flatten())
        .filter(|r| *r>0 && *r<=limit);
    if candidates.clone().any(|r|r==current) { Some(current) } else { candidates.next() }
}
struct Encoder {
    raw:*mut c_void,
    display:Arc<IntelVaDisplay>,
    rate:u64,
    rate_limit:u64,
    gop:c_int,
    adaptive:bool,
    generation:Option<u64>,
    force:bool,
    audit:Option<Arc<NativeTimingAudit>>,
}
// SAFETY: sole codec ownership moves to flestr's existing encoder worker.
// All codec calls are exclusive; libva display lifetime is retained by Arc.
unsafe impl Send for Encoder {}
impl Encoder {
    fn close(&mut self) {
        if !self.raw.is_null() {
            unsafe { zc_av_close(self.raw) };
            self.raw=ptr::null_mut();
        }
    }
    fn picture(&mut self, job: &EncoderSubmission, evidence:&mut NativeEncodeEvidence) -> Result<EncodeResult> {
        ensure!(!self.raw.is_null(),"closed VAAPI encoder");
        if job.target_video_bps == 0 || job.target_video_bps > self.rate_limit
            || (!self.adaptive && job.target_video_bps != self.rate) {
            return Ok(EncodeResult::Skipped);
        }
        if self.generation.is_some_and(|g| job.key.stream_generation<g) {
            return Ok(EncodeResult::Skipped);
        }
        let surface=job.frame.platform_surface()
            .and_then(|s| s.as_any().downcast_ref::<NativeSurface>())
            .context("foreign native surface")?;
        ensure!(Arc::ptr_eq(surface.slot.display().display(),&self.display),"foreign VA display");
        surface.poll_acquire()?;
        if job.target_video_bps!=self.rate {
            // The prior picture returned only after input reference release
            // and vaSyncSurface. Recreate serially, never run two encoders.
            // No in-place libavcodec rate-change capability is claimed.
            self.close();
            self.force=true;
            self.raw=open_codec(&self.display,job.target_video_bps,self.gop)?;
            self.rate=job.target_video_bps;
            evidence.applied_bitrate=self.rate;
            evidence.rate_change=Some(NativeRateChange {
                action:NativeRateAction::Recreated,attempted_bitrate:self.rate,
                candidate_status:None,rollback_status:None,
            });
            surface.poll_acquire()?;
        }
        let force=self.force || self.generation!=Some(job.key.stream_generation)
            || !matches!(job.refresh_intent,RefreshIntent::None);
        let mut packet=Packet::new();
        let id=surface.slot.surface().id();
        let pts=i64::try_from(job.pts_us)?;
        let r=unsafe { zc_av_picture(self.raw,id,pts,force as c_int,&mut packet) };
        if r<0 {
            // C may have retained the native reference (e.g. EAGAIN). Close
            // before returning ownership, then synchronize the actual surface.
            self.close();
        }
        let sync=unsafe { vaSyncSurface(self.display.handle(),id) };
        if sync!=0 {
            self.close();
            surface.slot.mark_uncertain();
            bail!("uncertain VAAPI input completion: {sync}; terminate isolated session");
        }
        ensure!(r==0,"persistent VAAPI submission/one-AU/refcount contract failed: {r}");
        surface.poll_acquire()?;
        ensure!(!packet.data.is_null() && packet.size>0,"empty VAAPI packet");
        self.generation=Some(job.key.stream_generation);
        self.force=false;
        let max=flestr_core::MAX_CODED_PACKET_BYTES.min(job.max_au_bytes_hint.unwrap_or(usize::MAX));
        if packet.size>max {
            self.force=true;
            return Ok(EncodeResult::Oversized { bytes:packet.size,requested_join:force });
        }
        // Copy coded bytes only, bounded before allocating.
        let bytes=unsafe { std::slice::from_raw_parts(packet.data,packet.size) }.to_vec();
        let raw=RawAccessUnit::inspect(VideoCodec::H264,&bytes);
        ensure!(raw.has_picture && raw.has_b_slice!=Some(true),"unexpected H264 AU");
        if force { ensure!(raw.idr_has_inline_parameter_sets==Some(true),"requested IDR missing inline SPS/PPS"); }
        evidence.pts_us=Some(u64::try_from(packet.pts)?);
        evidence.dts_us=Some(u64::try_from(packet.dts)?);
        evidence.original_inline_parameter_sets=raw.idr_has_inline_parameter_sets;
        Ok(EncodeResult::Au(EncodedAu {bytes,timestamps:Some(EncoderTimestamps {
            pts_us:job.pts_us,dts_us:job.pts_us })}))
    }
}
impl AsyncVideoEncoder for Encoder {
    fn max_in_flight(&self)->NonZeroUsize { NonZeroUsize::MIN }
    fn select_bitrate(&self,requested:u64,fallback:[Option<u64>;2])->Option<u64> {
        if self.adaptive { choose_rate(self.rate,self.rate_limit,requested,fallback) }
        else { (self.rate<=requested).then_some(self.rate) }
    }
    fn submit(&mut self,job:EncoderSubmission,done:CompletionToken) {
        let start=Instant::now();
        let mut evidence=NativeEncodeEvidence {pts_us:None,dts_us:None,
            original_inline_parameter_sets:None,requested_bitrate:job.target_video_bps,
            applied_bitrate:self.rate,rate_change:None,callback_latency:Default::default(),callback_at:None};
        let result=match self.picture(&job,&mut evidence) {
            Ok(result)=>result,
            Err(error)=>{self.force=true; EncodeResult::Failed(error)}
        };
        let key_tick=job.key.tick;
        let generation=job.key.stream_generation;
        drop(job);
        let finished=Instant::now();
        evidence.callback_latency=finished.duration_since(start);
        evidence.callback_at=done.timestamp();
        if let Some(audit)=&self.audit {
            audit.record(NativeTiming { tick:key_tick, generation, started:start, finished,
                recreated:evidence.rate_change.is_some(), requested_bps:evidence.requested_bitrate,
                applied_bps:evidence.applied_bitrate });
        }
        done.finish_with_evidence(result,evidence);
    }
    fn begin_drain(&mut self)->Result<()> { self.close(); Ok(()) }
    fn cancel(&mut self)->Result<()> { self.close(); Ok(()) }
}
impl Drop for Encoder { fn drop(&mut self) { self.close(); } }

#[cfg(test)]
mod rate_tests {
    use super::choose_rate;
    #[test]
    fn only_upstream_candidates_and_no_recreation_when_valid() {
        assert_eq!(choose_rate(12,12,6,[None,None]),Some(6));
        assert_eq!(choose_rate(6,12,12,[Some(6),Some(3)]),Some(6));
        assert_eq!(choose_rate(6,12,12,[None,None]),Some(12));
        assert_eq!(choose_rate(6,12,20,[Some(3),None]),Some(3));
        assert_eq!(choose_rate(6,12,20,[Some(0),None]),None);
    }
}

#[cfg(test)]
mod timing_tests {
    use super::*;
    #[test]
    fn timing_audit_is_bounded_and_nonblocking() {
        let audit=NativeTimingAudit::new(1);
        let now=Instant::now();
        let record=NativeTiming { tick:7, generation:0, started:now, finished:now,
            recreated:false, requested_bps:1, applied_bps:1 };
        audit.record(record);
        audit.record(NativeTiming { tick:8, ..record });
        let held=audit.rx.lock().unwrap();
        audit.record(NativeTiming { tick:9, ..record });
        drop(held);
        let mut records = Vec::new();
        audit.drain(|r| records.push(r)).unwrap();
        let dropped=audit.dropped();
        assert_eq!(records.len(),1);
        assert_eq!(records[0].tick,7);
        assert_eq!(dropped,2);
    }
}
