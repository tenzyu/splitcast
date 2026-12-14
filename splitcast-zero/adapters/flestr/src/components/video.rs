use splitcast_zero_evidence::{Profile, Report, host, HostResult, lifecycle::Proof};
use splitcast_zero_capture_control::AuthorizedEpoch;
use flestr_platform::IntelVaDisplay;
use crate::{Source, DisplayOwner, av_provider, diagnostic_display};
use splitcast_zero_encoding::pool::{PoolResource, VaDisplayResource};
use splitcast_zero_reactive::{Access, Error, Ref, Resource, Retirement};
use std::{cell::RefCell, sync::Arc};

pub struct VaDisplay(Arc<IntelVaDisplay>);
impl Resource for VaDisplay {
    type Props = ();
    type Inputs = ();
    fn mount(_: &(), _: &(), _: &Access<'_>) -> HostResult<Self> {
        Ok(Self(host(diagnostic_display())?))
    }
    fn retire(&mut self, _: &Self::Props, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Retirement> { Ok(Retirement::Ready) }
}
impl VaDisplayResource for VaDisplay {
    type Device = DisplayOwner;
    fn owner(&self) -> DisplayOwner { DisplayOwner(self.0.clone()) }
}
pub type VideoPool = PoolResource<VaDisplay>;
pub type SourceInputs<Display = VaDisplay, Epoch = AuthorizedEpoch, Pool = VideoPool> =
    (Ref<Display>, Ref<Epoch>, Ref<Pool>);

pub struct VideoSource {
    pub(super) source: RefCell<Option<Source>>,
    pub(super) timing: Option<Arc<av_provider::NativeTimingAudit>>,
}
impl Resource for VideoSource {
    type Props = (Profile, Report);
    type Inputs = SourceInputs;
    fn mount((profile, _): &Self::Props, (display, epoch, pool): &Self::Inputs, a: &Access<'_>) -> HostResult<Self> {
        let epoch = a.get(epoch)?.epoch()?.clone();
        let mut source = host(Source::with_pool(a.get(display)?.0.clone(), epoch, av_provider::BACKEND, a.get(pool)?.borrow_owner()))?;
        let timing = profile.detailed().then(|| Arc::new(av_provider::NativeTimingAudit::new(1024)));
        if let Some(timing) = &timing { source.set_native_timing_audit(timing.clone()); }
        Ok(Self { source: RefCell::new(Some(source)), timing })
    }
    fn retire(&mut self, (_, report): &Self::Props, (_, epoch, _): &Self::Inputs, a: &Access<'_>) -> HostResult<Retirement> {
        if report.closing().draining() && !a.get(epoch)?.epoch()?.is_current() {
            report.media_failed("source epoch changed before final retirement");
        }
        if self.source.get_mut().as_ref().is_some_and(|source| !source.pool_released()) {
            report.session.borrow_mut().completion.gpu_pool = Proof::Failed;
            return Err(Error::new("GPU retirement unproven; retain native dependency closure"));
        }
        drop(self.source.get_mut().take());
        Ok(Retirement::Ready)
    }
}
