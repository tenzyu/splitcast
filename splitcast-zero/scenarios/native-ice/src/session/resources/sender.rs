use super::super::{config::{Mode, Profile, Stop}, report::Report};
use super::{capture::AuthorizedEpoch, evidence::JournalWriter, transport::Link, video::VideoSource, host, HostResult};
use splitcast_zero_reactive::{Access, Consume, Error, Readiness, Ref, Resource, Retirement};
use std::cell::RefCell;
mod live;
pub(in crate::session) use live::Live;

#[derive(Clone, PartialEq, Eq)]
pub(in crate::session) struct SenderSpec {
    pub mode: Mode,
    pub profile: Profile,
    pub stop: Stop,
    pub report: Report,
}
impl SenderSpec {
    fn remote(&self) -> bool { self.mode == Mode::Remote }
}

pub(in crate::session) struct ManagedSender {
    pub(in crate::session::resources) live: RefCell<Live>,

}
impl Resource for ManagedSender {
    type Props = SenderSpec;
    type Inputs = (Ref<VideoSource>, Consume<Link>, Ref<JournalWriter>, Ref<AuthorizedEpoch>);
    fn mount(p: &SenderSpec, (source, link, _, _): &Self::Inputs, a: &Access<'_>) -> HostResult<Self> {
        let live = host(Live::start(p, a.get(source)?, a.take(link)?))?;
        Ok(Self { live: RefCell::new(live) })
    }
    fn ready(&mut self, p: &SenderSpec, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Readiness> {
        host(self.live.get_mut().ready(p.stop))
    }
    fn retire(&mut self, p: &SenderSpec, (source, link, journal, epoch): &Self::Inputs, a: &Access<'_>) -> HostResult<Retirement> {
        let source = a.get(source)?;
        let link = a.get(link.reference())?;
        let journal = a.get(journal)?;
        let epoch = a.get(epoch)?;
        let mut journal = journal.journal.borrow_mut();
        let journal = journal.as_mut().ok_or_else(|| Error::new("journal retired before sender"))?;
        host(self.live.get_mut().retire(p, source, &mut link.inner.borrow_mut(), journal, epoch.epoch()?))?;

        Ok(Retirement::Ready)
    }
}
