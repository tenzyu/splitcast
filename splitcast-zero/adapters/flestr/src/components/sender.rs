use splitcast_zero_evidence::{Profile, Report, host, HostResult};
use splitcast_zero_capture_control::{AuthorizedEpoch, Stop};
use splitcast_zero_transport::components::Mode;
use super::{DrivePorts, SenderPorts, SenderInputs, evidence::JournalWriter, link::Link, video::VideoSource};
use splitcast_zero_reactive::{Access, AffineResource, Error, Readiness, Resource, Retirement, Transfer};
use std::cell::RefCell;
mod live;
use live::Live;

#[derive(Clone, PartialEq, Eq)]
pub struct SenderSpec {
    pub mode: Mode,
    pub profile: Profile,
    pub stop: Stop,
    pub report: Report,
}
impl SenderSpec {
    fn remote(&self) -> bool { self.mode == Mode::Remote }
}

pub struct ManagedSender {
    live: RefCell<Live>,
    pcm: Option<Transfer<Pcm>>,
}
impl ManagedSender {
    pub(super) fn drive(&self, p: &super::StreamSpec, source: &VideoSource, epoch: &AuthorizedEpoch,
        journal: &JournalWriter, a: &Access<'_>) -> HostResult<()> {
        let mut live = self.live.try_borrow_mut().map_err(|_| Error::new("sender already driving"))?;
        let mut journal = journal.active()?;
        host(live.drive(p.mode, p.profile, p.seconds, p.stop, &p.report, source,
            &mut journal, epoch.epoch()?, || Ok(a.check_dependencies()?)))
    }
}
impl SenderPorts for ManagedSender {
    type Drive = DrivePorts<VideoSource, AuthorizedEpoch, JournalWriter>;
    type Link = Link;
    type Recorder = splitcast_zero_transport::components::RawRecording;
}
impl Resource for ManagedSender {
    type Props = SenderSpec;
    type Inputs = SenderInputs<Self>;
    fn mount(p: &SenderSpec, ((source, _, _), link, _): &Self::Inputs, a: &Access<'_>) -> HostResult<Self> {
        // Validate the required recorder before claiming the one-shot driver.
        a.check_dependencies().map_err(|e| Error::rejected(e.to_string()))?;
        let live = host(Live::start(p, a.get(source)?, a.take(link)?))?;
        Ok(Self { live: RefCell::new(live), pcm: None })
    }
    fn ready(&mut self, p: &SenderSpec, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Readiness> {
        let live = self.live.get_mut();
        let readiness = host(live.ready(p.stop))?;
        if readiness == Readiness::Ready && self.pcm.is_none() {
            let clock = live.clock()?.clone();
            let input = live.handle.take_clocked_pcm_input().ok_or_else(|| Error::new("missing clocked PCM producer"))?;
            self.pcm = Some(Transfer::new(Pcm { clock, input }));
        }
        Ok(readiness)
    }
    fn retire(&mut self, p: &SenderSpec, ((source, epoch, journal), link, _): &Self::Inputs, a: &Access<'_>) -> HostResult<Retirement> {
        drop(self.pcm.take()); // release an unconsumed input before worker join
        let source = a.get(source)?;
        let link = a.get(link.reference())?;
        let journal = a.get(journal)?;
        let epoch = a.get(epoch)?;
        let mut journal = journal.active()?;
        host(self.live.get_mut().retire(p, source, &mut link.inner.borrow_mut(), &mut journal, epoch.epoch()?))?;

        Ok(Retirement::Ready)
    }
}


/// The Flestr-specific binding of the independent audio domain.
pub struct Pcm {
    clock: flestr::CaptureClock,
    input: flestr::ClockedPcmInput,
}
impl AffineResource for ManagedSender {
    type Payload = Pcm;
    fn transfer(&self) -> HostResult<&Transfer<Pcm>> {
        self.pcm.as_ref().ok_or_else(|| Error::new("PCM producer unpublished"))
    }
}
impl splitcast_zero_audio::PcmSource for ManagedSender { type Sink = Pcm; }
impl splitcast_zero_audio::PcmSink for Pcm {
    fn origin(&self) -> std::time::Instant { self.clock.origin }
    fn sender_time_us(&self, now: std::time::Instant) -> u64 { self.clock.sender_time_us(now) }
    fn initial_silence(&mut self, elapsed_us: u64) -> anyhow::Result<()> {
        self.input.insert_initial_silence(elapsed_us).map_err(|_| anyhow::anyhow!("initial PCM alignment rejected"))
    }
    fn submit(&mut self, position: u64, samples: Vec<i16>, end: u64, sender_us: u64) -> anyhow::Result<()> {
        self.input.try_submit(position, samples, flestr::media::DeviceClockObservation {
            device_epoch: 0, sample_position: end, sender_us,
            source: flestr::media::ClockObservationSource::CallbackArrival,
        }).map_err(|_| anyhow::anyhow!("clocked PCM ingress refused; no silent drop"))
    }
}
