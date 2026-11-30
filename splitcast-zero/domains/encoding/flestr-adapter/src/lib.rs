//! Experimental same-display adapter for the pinned flestr source.
//! No independent scheduler, encoder, network stack, or service.
//! Do not use for normal gameplay before physical acceptance.
use anyhow::{Result, ensure, Context};
use flestr::{LiveCaptureInput, SenderHandle, VideoMode};
use flestr_media::{
    AdapterPreference, BackendChoice, CaptureMetadata, ColorMetadata, CropRect,
    EncodeCaps, EncodeTarget, FenceState, FrameDesc, InputError, NativePreference,
    NativeSurfaceKind, NativeTransfer, PixelFormat, VideoBackend, VideoConfig, VideoFrame,
};
use flestr_platform::{IntelVaDisplay, VaNv12Surface};
use splitcast_zero_encoding::{Epoch, Frame, vaapi::{CODED, VISIBLE, Nv12, Vpp}};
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
}

impl Source {
    /// Two slots initially: a retained latest frame and one candidate.
    /// A busy native reader prevents reuse; there is no extra allocation or
    /// producer backpressure when the pool is exhausted.
    pub fn new(display: Arc<IntelVaDisplay>, epoch: Arc<Epoch>) -> Result<Self> {
        ensure!(epoch.is_current(), "R10 source epoch revoked");
        let slots = (0..2).map(|_| Slot::new(display.clone()).map(Arc::new))
            .collect::<Result<Vec<_>>>()?;
        let vpp = unsafe { Vpp::new(display.handle())? };
        Ok(Self { vpp, display, slots, epoch, previous: None, next_id: 1, terminal: false })
    }

    /// Pass this to SenderMedia.video and use spawn_live_capture with the
    /// upstream registry. Reject fallback to CPU or a different adapter.
    pub fn video_mode(&self, config: VideoConfig) -> Result<VideoMode> {
        ensure!(config.backend == BackendChoice::Require(VideoBackend::QSV),
            "native R10 adapter requires QSV, no software fallback");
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
        ensure!(self.epoch.is_current(), "R10 source epoch revoked");
        // Only the source owns a strong reference when a slot is free.
        // No external Weak reference exists and no caller can acquire one.
        let Some(slot) = self.slots.iter().find(|slot| Arc::strong_count(slot) == 1).cloned()
            else { return Ok(Update::PoolBusy) };
        let Some(offer) = self.epoch.acquire(self.previous.as_ref(), deadline_ns)?
            else { return Ok(Update::NoOffer) };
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
        let native = unsafe { VaNv12Surface::retain(self.display.clone(), id, desc,
            slot, Arc::new(|| Ok(FenceState::Ready)))? };
        let frame = VideoFrame::from_platform(CaptureMetadata {
            capture_id,
            // The broker's commit_ns is not sender-relative source time.
            // Preserve raw evidence separately; let upstream use arrival time.
            source_timestamp_us: None,
            declared_tick: tick,
        }, Box::new(native))?;
        ensure!(self.epoch.is_current(), "R10 epoch revoked before publication");
        match input.try_update(frame) {
            Ok(()) => Ok(Update::Published { frame: evidence.frame, capture_id, vpp_ns: evidence.elapsed_ns }),
            Err(InputError::Full(_)) => Ok(Update::InputFull),
            Err(error) => Err(error.into()),
        }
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
}
