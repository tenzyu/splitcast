mod pipewire;
use pipewire::AudioCapture;
pub use splitcast_zero_evidence::AudioSummary;
pub const HZ: u32 = pipewire::HZ;
use splitcast_zero_capture_control::{AuthorizedEpoch, Stop};
use splitcast_zero_evidence::{Report, host, HostResult, lifecycle::Proof};
use splitcast_zero_reactive::{Access, AffineResource, Consume, Health, Ref, Resource, Retirement};
use std::cell::RefCell;

pub struct AudioDevice(pub u64);
impl Resource for AudioDevice {
    type Props = Stop;
    type Inputs = Ref<AuthorizedEpoch>;
    fn mount(stop: &Stop, capture: &Self::Inputs, a: &Access<'_>) -> HostResult<Self> {
        Ok(Self(host(pipewire::discover(a.get(capture)?.process_group()?, stop.0))?))
    }
    fn retire(&mut self, _: &Self::Props, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Retirement> { Ok(Retirement::Ready) }
}
pub struct AudioTap<S: PcmSource> {
    marker: std::marker::PhantomData<fn() -> S>,
    audio: RefCell<AudioCapture>,
}
impl<S: PcmSource> Resource for AudioTap<S> {
    type Props = Report;
    type Inputs = (Consume<S>, Ref<AudioDevice>);
    fn mount(_: &Report, (sender, serial): &Self::Inputs, a: &Access<'_>) -> HostResult<Self> {
        let serial = a.get(serial)?.0;
        let sink = a.take(sender)?;
        let audio = host(AudioCapture::start(serial, sink))?;
        Ok(Self { audio: RefCell::new(audio), marker: std::marker::PhantomData })
    }
    fn observe(&self, _: &Report, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Health> {
        host(self.audio.borrow_mut().check())?;
        Ok(Health::Current)
    }
    fn retire(&mut self, report: &Report, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Retirement> {
        // Both abort and graceful drain must prove child exit AND worker join.
        let result = self.audio.get_mut().finish().inspect_err(|_| {
            report.graceful.set(false);
            report.session.borrow_mut().completion.audio_capture = Proof::Failed;
        })?;
        if report.graceful.get() {
            match result {
                Ok(summary) => {
                    let mut s = report.session.borrow_mut();
                    s.audio = Some(summary);
                    s.completion.audio_capture = Proof::Verified;
                }
                Err(e) => {
                    report.session.borrow_mut().completion.audio_capture = Proof::Failed;
                    report.fail("media", e);
                    report.graceful.set(false);
                }
            }
        }
        Ok(Retirement::Ready)
    }
}


/// A clocked PCM consumer. Implementations must reject rather than silently
/// discard an admitted block. All methods execute on the owned audio worker.
pub trait PcmSink: Send + 'static {
    fn origin(&self) -> std::time::Instant;
    fn sender_time_us(&self, now: std::time::Instant) -> u64;
    fn initial_silence(&mut self, elapsed_us: u64) -> anyhow::Result<()>;
    fn submit(&mut self, position: u64, samples: Vec<i16>, end: u64, sender_us: u64) -> anyhow::Result<()>;
}
pub trait PcmSource: AffineResource<Payload = Self::Sink> {
    type Sink: PcmSink;
}
