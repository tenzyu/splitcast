mod pipewire;
use pipewire::AudioCapture;
pub(in crate::session) use pipewire::{AudioSummary, HZ};
use super::super::report::lifecycle::Proof;
use super::super::{config::Stop, report::Report};
use super::{capture::Authorization, sender::ManagedSender, host, HostResult};
use splitcast_zero_reactive::{Access, Error, Health, Ref, Resource, Retirement};
use std::cell::RefCell;

pub(in crate::session) struct AudioDevice(pub u64);
impl Resource for AudioDevice {
    type Props = Stop;
    type Inputs = Ref<Authorization>;
    fn mount(stop: &Stop, capture: &Self::Inputs, a: &Access<'_>) -> HostResult<Self> {
        Ok(Self(host(pipewire::discover(a.get(capture)?.process_group(), stop.0))?))
    }
    fn retire(&mut self, _: &Self::Props, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Retirement> { Ok(Retirement::Ready) }
}
pub(in crate::session) struct AudioTap {
    audio: RefCell<Option<AudioCapture>>,
}
impl Resource for AudioTap {
    type Props = Report;
    type Inputs = (Ref<ManagedSender>, Ref<AudioDevice>);
    fn mount(_: &Report, (sender, serial): &Self::Inputs, a: &Access<'_>) -> HostResult<Self> {
        let live = a.get(sender)?.live.borrow();
        let serial = a.get(serial)?.0;
        let audio = host(AudioCapture::start(serial, &live.handle, live.clock()?.clone()))?;
        Ok(Self { audio: RefCell::new(Some(audio)) })
    }
    fn observe(&self, _: &Report, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Health> {
        let mut audio = self.audio.borrow_mut();
        host(audio.as_mut().ok_or_else(|| Error::new("audio closed"))?.check())?;
        Ok(Health::Current)
    }
    fn retire(&mut self, report: &Report, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Retirement> {
        if let Some(audio) = self.audio.get_mut().take() {
            if report.graceful.get() {
                match audio.finish() {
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
        }
        Ok(Retirement::Ready)
    }
}
