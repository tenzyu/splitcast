mod raw;
mod obs;
use raw::Recorder;
use obs::Production;
pub use obs::ProductionBackend;
use obs::ProductionConfig;
use super::evidence::RunDirectory;
use super::super::report::lifecycle::Proof;
use super::super::report::Report;
use super::{transport::RemotePeer, host, HostResult};
use splitcast_zero_reactive::{Access, Error, Health, Ref, Resource, Retirement};
use std::cell::RefCell;

#[derive(Clone, PartialEq, Eq)]
pub(in crate::session) struct RecorderSpec {
    pub seconds: u64,
    pub max_bytes: u64,
    pub report: Report,
}

pub(in crate::session) struct RawRecording {
    inner: RefCell<Option<Recorder>>,
}
impl Resource for RawRecording {
    type Props = RecorderSpec;
    type Inputs = (Ref<RemotePeer>, Ref<RunDirectory>);
    fn mount(p: &RecorderSpec, (peer, run): &Self::Inputs, a: &Access<'_>) -> HostResult<Self> {
        let ssh = &a.get(peer)?.ssh;
        let id = &a.get(run)?.id;
        let recorder = host(Recorder::start(ssh, id, p.seconds, p.max_bytes))?;

        Ok(Self { inner: RefCell::new(Some(recorder)) })
    }
    fn observe(&self, p: &RecorderSpec, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Health> {
        if let Some(recorder) = self.inner.borrow_mut().as_mut() {
            if let Some(status) = host(recorder.poll_exit())? {
                p.report.session.borrow_mut().completion.recorder_flush = Proof::Failed;
                return Err(Error::new(format!("recorder exited before source seal: {status}")));
            }
        }
        Ok(Health::Current)
    }
    fn retire(&mut self, p: &RecorderSpec, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Retirement> {
        if p.report.graceful.get() {
            if let Some(r) = self.inner.get_mut().as_mut() {
                let result = r.finish();
                p.report.session.borrow_mut().completion.recorder_flush =
                    if result.is_ok() { Proof::Verified } else { Proof::Unknown };
                if let Err(e) = result { p.report.fail("media", e); }
            }
        }

        Ok(Retirement::Ready)
    }
}

/// Validates optional OBS requirements before capture authorization. The
/// transport peer does not know that OBS exists.
pub(in crate::session) struct ObsSetup(ProductionConfig);
impl Resource for ObsSetup {
    type Props = (ProductionBackend, u64);
    type Inputs = Ref<RemotePeer>;
    fn mount((backend, seconds): &Self::Props, peer: &Self::Inputs, a: &Access<'_>) -> HostResult<Self> {
        Ok(Self(host(ProductionConfig::resolve(&a.get(peer)?.ssh, *backend, *seconds))?))
    }
    fn retire(&mut self, _: &Self::Props, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Retirement> {
        Ok(Retirement::Ready)
    }
}

pub(in crate::session) struct ObsProduction {
    inner: RefCell<Option<Production>>,
}
impl Resource for ObsProduction {
    type Props = (u64, Report);
    type Inputs = (Ref<RemotePeer>, Ref<RunDirectory>, Ref<ObsSetup>);
    fn mount((seconds, report): &Self::Props, (peer, run, setup): &Self::Inputs, a: &Access<'_>) -> HostResult<Self> {
        let config = a.get(setup)?.0.clone();
        let ssh = &a.get(peer)?.ssh;
        let id = &a.get(run)?.id;
        let child = match Production::start(ssh, config, id, *seconds) {
            Ok(child) => Some(child),
            Err(e) => {
                report.session.borrow_mut().completion.production_flush = Proof::Failed;
                report.fail("production", e);
                None
            }
        };
        Ok(Self { inner: RefCell::new(child) })
    }
    fn observe(&self, (_, report): &Self::Props, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Health> {
        // Optional production is not authority over the raw media session.
        if report.session.borrow().completion.production_flush != Proof::Failed {
            if let Some(child) = self.inner.borrow_mut().as_mut() {
                if let Err(error) = child.poll() {
                    report.session.borrow_mut().completion.production_flush = Proof::Failed;
                    report.fail("production", error);
                }
            }
        }
        Ok(Health::Current)
    }
    fn retire(&mut self, (_, report): &Self::Props, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Retirement> {
        // Production survives the source and journal, including capture
        // authorization release; its own decoder/hash has a separate receipt.
        if report.graceful.get() && report.media_ok() && report.auth_ok()
            && report.session.borrow().completion.production_flush != Proof::Failed {
            if let Some(child) = self.inner.get_mut().as_mut() {
                match child.finish() {
                    Ok(()) => report.session.borrow_mut().completion.production_flush = Proof::Verified,
                    Err(e) => {
                        report.session.borrow_mut().completion.production_flush = Proof::Failed;
                        report.fail("production", e);
                    }
                }
            }
        }
        Ok(Retirement::Ready)
    }
}
