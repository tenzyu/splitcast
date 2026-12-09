use super::super::{config::{Config, Stop}, report::Report};
use super::{audio::AudioTap, capture::AuthorizedEpoch, evidence::JournalWriter, recording::{ObsProduction, RawRecording}, sender::ManagedSender, transport::Link, video::VideoSource, host, HostResult};
use splitcast_zero_reactive::{Access, Error, Ref, Resource, Retirement, Task};

#[derive(Clone, PartialEq, Eq)]
pub(in crate::session) struct StreamSpec {
    pub config: Config,
    pub stop: Stop,
    pub report: Report,
}

pub(in crate::session) struct Stream;
impl Resource for Stream {
    type Props = StreamSpec;
    type Inputs = (
        Ref<AudioTap>, Option<Ref<ObsProduction>>, Option<Ref<RawRecording>>, Ref<Link>,
        Ref<ManagedSender>, Ref<VideoSource>, Ref<AuthorizedEpoch>, Ref<JournalWriter>,
    );

    fn mount(_: &StreamSpec, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Self> { Ok(Self) }
    fn retire(&mut self, _: &StreamSpec, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Retirement> {
        // Foreground operation has returned. There is no hidden worker.
        Ok(Retirement::Ready)
    }
}
impl Task for Stream {
    type Output = ();
    fn run(&mut self, p: &StreamSpec, (_, _, _, _, sender, source, epoch, journal): &Self::Inputs,
        a: &Access<'_>) -> HostResult<()> {
        let mut live = a.get(sender)?.live.borrow_mut();
        let mut journal = a.get(journal)?.journal.borrow_mut();
        let source = a.get(source)?;
        let epoch = a.get(epoch)?.epoch()?;
        host(live.drive(p.config, p.stop, &p.report, source,
            journal.as_mut().ok_or_else(|| Error::new("journal closed"))?,
            epoch, || Ok(a.check_dependencies()?)))
    }
}
