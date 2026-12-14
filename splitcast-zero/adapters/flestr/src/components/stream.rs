use splitcast_zero_capture_control::{AuthorizedEpoch, Stop};
use splitcast_zero_evidence::{Profile, Report, HostResult};
use splitcast_zero_transport::components::{Mode, RawRecording};
use splitcast_zero_audio::AudioTap;
use super::{evidence::JournalWriter, sender::ManagedSender, link::Link, video::VideoSource};
use splitcast_zero_reactive::{Access, Ref, Resource, Retirement, Task, Watch};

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
        Watch<AudioTap<ManagedSender>>, Option<Watch<P>>, Option<Watch<RawRecording>>, Watch<Link>,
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
        a.get(sender)?.drive(p, a.get(source)?, a.get(epoch)?, a.get(journal)?, a)
    }
}
