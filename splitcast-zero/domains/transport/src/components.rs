//! Remote endpoint and raw recording resource contracts.
mod raw;
mod local_receiver;
pub use local_receiver::LocalReceiver;
mod sink;
pub use sink::{RecordingSink, RecordingSource};
pub mod ssh;
use raw::Recorder;
use splitcast_zero_evidence::{HostResult, Report, RunDirectory, host, lifecycle::Proof};
use splitcast_zero_reactive::{
    Access, Component, Error, Health, Readiness, Ref, Resource, Retirement, Scope,
};
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Remote,
    Loopback,
}

/// A remote peer exists only when a remote session is desired.
pub struct RemotePeer {
    pub ssh: Rc<crate::SshPeer>,
    pub config: crate::IceConfig,
}
impl Resource for RemotePeer {
    type Props = EvidencePeer;
    type Inputs = ();
    fn mount(evidence: &EvidencePeer, _: &(), _: &Access<'_>) -> HostResult<Self> {
        let ssh = Rc::new(host(crate::SshPeer::from_env())?);
        evidence.register(ssh.clone());
        let config = host(crate::IceConfig::resolve(&ssh))?;
        host(ssh::preflight(&ssh, config.receiver()))?;
        Ok(Self { ssh, config })
    }
    fn retire(
        &mut self,
        _: &Self::Props,
        _: &Self::Inputs,
        _: &Access<'_>,
    ) -> HostResult<Retirement> {
        Ok(Retirement::Ready)
    }
}

/// Non-media SSH endpoint retained for terminal receipt collection. No Driver,
/// worker, recorder, GPU object or authorization is owned by this capability.
#[derive(Clone, Default)]
pub struct EvidencePeer(Rc<RefCell<Option<Rc<crate::SshPeer>>>>);
impl PartialEq for EvidencePeer {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for EvidencePeer {}
impl EvidencePeer {
    pub fn register(&self, peer: Rc<crate::SshPeer>) {
        *self.0.borrow_mut() = Some(peer);
    }
    pub fn endpoint(&self) -> Option<Rc<crate::SshPeer>> {
        self.0.borrow().clone()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct RecorderSpec {
    pub seconds: u64,
    pub max_bytes: u64,
    pub report: Report,
}

pub struct RawRecording {
    inner: RefCell<Option<Recorder>>,
}
impl Resource for RawRecording {
    type Props = RecorderSpec;
    type Inputs = (Ref<RemotePeer>, Ref<RunDirectory>);
    fn mount(p: &RecorderSpec, (peer, run): &Self::Inputs, a: &Access<'_>) -> HostResult<Self> {
        let ssh = &a.get(peer)?.ssh;
        let id = &a.get(run)?.id;
        let recorder = host(Recorder::start(ssh, id, p.seconds, p.max_bytes))?;

        Ok(Self {
            inner: RefCell::new(Some(recorder)),
        })
    }
    fn ready(
        &mut self,
        _: &RecorderSpec,
        _: &Self::Inputs,
        _: &Access<'_>,
    ) -> HostResult<Readiness> {
        let recorder = self
            .inner
            .get_mut()
            .as_mut()
            .ok_or_else(|| Error::new("recorder owner missing"))?;
        host(recorder.ready(std::time::Duration::from_secs(15)))?;
        Ok(Readiness::Ready)
    }
    fn observe(&self, p: &RecorderSpec, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Health> {
        if let Some(recorder) = self.inner.borrow_mut().as_mut() {
            if let Some(status) = host(recorder.poll_exit())? {
                p.report.session.borrow_mut().completion.recorder_flush = Proof::Failed;
                return Err(Error::new(format!(
                    "recorder exited before source seal: {status}"
                )));
            }
        }
        Ok(Health::Current)
    }
    fn retire(
        &mut self,
        p: &RecorderSpec,
        _: &Self::Inputs,
        _: &Access<'_>,
    ) -> HostResult<Retirement> {
        if let Some(r) = self.inner.get_mut().as_mut() {
            if p.report.closing().draining() {
                match r.finish() {
                    Ok(()) => {
                        p.report.session.borrow_mut().completion.recorder_flush = Proof::Verified;
                        return Ok(Retirement::Ready);
                    }
                    Err(e) => p.report.media_failed(e),
                }
            }
            r.request_abort();
            p.report.session.borrow_mut().completion.recorder_flush = Proof::Unknown;
            return Err(Error::new("remote recorder retirement unconfirmed"));
        }
        Ok(Retirement::Ready)
    }
}

/// A remote endpoint always carries its recording capability.
pub struct RemoteOutput<P, R, U>(std::marker::PhantomData<fn() -> (P, R, U)>);
impl<P, R, U> Component for RemoteOutput<P, R, U>
where
    P: Resource<Props = EvidencePeer, Inputs = ()>,
    U: Resource,
    R: Resource<Props = RecorderSpec, Inputs = (Ref<P>, Ref<U>)>,
{
    type Props = (EvidencePeer, Ref<U>, RecorderSpec);
    type Output = (Ref<P>, Ref<R>);
    fn render(
        scope: &mut Scope<'_>,
        (evidence, run, spec): Self::Props,
    ) -> HostResult<Self::Output> {
        let peer = scope.resource::<P>("peer", evidence, ())?;
        let recorder = scope.resource::<R>("recording", spec, (peer.clone(), run))?;
        Ok((peer, recorder))
    }
}
