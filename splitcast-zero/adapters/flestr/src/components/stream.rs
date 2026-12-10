use splitcast_zero_capture_control::{AuthorizedEpoch, Stop};
use splitcast_zero_evidence::{Profile, Report, host, HostResult};
use splitcast_zero_transport::components::{Mode, RawRecording};
use splitcast_zero_audio::AudioTap;
use super::{evidence::JournalWriter, sender::ManagedSender, link::Link, video::VideoSource};
use splitcast_zero_reactive::{Access, Error, Ref, Resource, Retirement, Task};

#[derive(Clone, PartialEq, Eq)]
pub struct StreamSpec {
    pub mode: Mode,
    pub profile: Profile,
    pub seconds: u64,
    pub stop: Stop,
    pub report: Report,
}

pub struct Stream<P: Resource>(std::marker::PhantomData<fn() -> P>);
impl<P: Resource> Resource for Stream<P> {
    type Props = StreamSpec;
    type Inputs = (
        Ref<AudioTap<ManagedSender>>, Option<Ref<P>>, Option<Ref<RawRecording>>, Ref<Link>,
        Ref<ManagedSender>, Ref<VideoSource>, Ref<AuthorizedEpoch>, Ref<JournalWriter>,
    );

    fn mount(_: &StreamSpec, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Self> { Ok(Self(std::marker::PhantomData)) }
    fn retire(&mut self, _: &StreamSpec, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Retirement> {
        // Foreground operation has returned. There is no hidden worker.
        Ok(Retirement::Ready)
    }
}
impl<P: Resource> Task for Stream<P> {
    type Output = ();
    fn run(&mut self, p: &StreamSpec, (_, _, _, _, sender, source, epoch, journal): &Self::Inputs,
        a: &Access<'_>) -> HostResult<()> {
        let mut live = a.get(sender)?.live.borrow_mut();
        let mut journal = a.get(journal)?.journal.borrow_mut();
        let source = a.get(source)?;
        let epoch = a.get(epoch)?.epoch()?;
        host(live.drive(p.mode, p.profile, p.seconds, p.stop, &p.report, source,
            journal.as_mut().ok_or_else(|| Error::new("journal closed"))?,
            epoch, || Ok(a.check_dependencies()?)))
    }
}
