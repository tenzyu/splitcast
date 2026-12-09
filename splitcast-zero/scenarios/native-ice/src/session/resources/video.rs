use super::super::report::lifecycle::Proof;
use super::super::{config::Profile, report::Report};
use super::{capture::AuthorizedEpoch, host, HostResult};
use flestr_platform::IntelVaDisplay;
use splitcast_zero_flestr::{Source, av_provider, diagnostic_display};
use splitcast_zero_reactive::{Access, Error, Ref, Resource, Retirement};
use std::{cell::RefCell, sync::Arc};

pub(in crate::session) struct VaDisplay(Arc<IntelVaDisplay>);
impl Resource for VaDisplay {
    type Props = ();
    type Inputs = ();
    fn mount(_: &(), _: &(), _: &Access<'_>) -> HostResult<Self> {
        Ok(Self(host(diagnostic_display())?))
    }
    fn retire(&mut self, _: &Self::Props, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Retirement> { Ok(Retirement::Ready) }
}
pub(in crate::session) struct VideoSource {
    pub(in crate::session::resources) source: RefCell<Option<Source>>,
    pub(in crate::session::resources) timing: Option<Arc<av_provider::NativeTimingAudit>>,
}
impl Resource for VideoSource {
    type Props = (Profile, Report);
    type Inputs = (Ref<VaDisplay>, Ref<AuthorizedEpoch>);
    fn mount((profile, _): &Self::Props, (display, epoch): &Self::Inputs, a: &Access<'_>) -> HostResult<Self> {
        let epoch = a.get(epoch)?.epoch()?.clone();
        let mut source = host(Source::new_vaapi(a.get(display)?.0.clone(), epoch))?;
        let timing = profile.detailed().then(|| Arc::new(av_provider::NativeTimingAudit::new(1024)));
        if let Some(timing) = &timing { source.set_native_timing_audit(timing.clone()); }
        Ok(Self { source: RefCell::new(Some(source)), timing })
    }
    fn retire(&mut self, (_, report): &Self::Props, (_, epoch): &Self::Inputs, a: &Access<'_>) -> HostResult<Retirement> {
        if report.graceful.get() && !a.get(epoch)?.epoch()?.is_current() {
            report.fail("media", "source epoch changed before final retirement");
        }
        if self.source.get_mut().as_ref().is_some_and(|source| !source.pool_released()) {
            report.session.borrow_mut().completion.gpu_pool = Proof::Failed;
            return Err(Error::new("GPU retirement unproven; retain native dependency closure"));
        }
        drop(self.source.get_mut().take());
        Ok(Retirement::Ready)
    }
}
