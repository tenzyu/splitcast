//! Remote endpoint and raw recording resource contracts.
mod local_receiver;
mod raw;
pub use local_receiver::LocalReceiver;
mod sink;
pub use sink::{RecordingSink, RecordingSource};
pub mod ssh;
use raw::Recorder;
use splitcast_zero_evidence::{HostResult, Report, RunDirectory, host, lifecycle::Proof};
use splitcast_zero_reactive::{
    Access, Component, Error, Health, Readiness, Ref, Resource, Retirement, Scope,
};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Remote,
    Loopback,
}

/// A remote peer exists only when a remote session is desired.
pub struct RemotePeer {
    pub ssh: Rc<crate::SshPeer>,
    config: crate::IceConfig,
    receiver: RefCell<Weak<ReceiverSession>>,
}
impl Resource for RemotePeer {
    type Props = EvidencePeer;
    type Inputs = ();
    fn mount(evidence: &EvidencePeer, _: &(), _: &Access<'_>) -> HostResult<Self> {
        let ssh = Rc::new(host(crate::SshPeer::from_env())?);
        evidence.register(ssh.clone());
        let config = host(crate::IceConfig::resolve(&ssh))?;
        host(ssh::preflight(&ssh, config.receiver()))?;
        Ok(Self {
            ssh,
            config,
            receiver: RefCell::default(),
        })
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

// The reader outlives the receiver process. It must retain evidence for
// that exact connection, never re-resolve a later run on the same peer.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Subscription {
    Available,
    Claimed,
    Finished,
    Aborted,
}

pub(super) struct ReceiverSession {
    run: String,
    state: Cell<Subscription>,
}
impl ReceiverSession {
    pub(super) fn new(run: &str) -> Self {
        Self {
            run: run.to_owned(),
            state: Cell::new(Subscription::Available),
        }
    }
    fn claim(&self, run: &str) -> HostResult<()> {
        if self.run != run || self.state.get() != Subscription::Available {
            return Err(Error::rejected(
                "receiver subscription unavailable for this run",
            ));
        }
        self.state.set(Subscription::Claimed);
        Ok(())
    }
    pub(super) fn abort(&self) {
        if self.state.get() != Subscription::Finished {
            self.state.set(Subscription::Aborted);
        }
    }
    pub(super) fn finish(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.state.get() != Subscription::Aborted,
            "aborted receiver cannot certify drain"
        );
        self.state.set(Subscription::Finished);
        Ok(())
    }
    pub(super) fn drained(&self) -> bool {
        self.state.get() == Subscription::Finished
    }
}
impl RemotePeer {
    pub fn connect(
        &self,
        run: &RunDirectory,
        lifetime: u64,
    ) -> HostResult<(
        flestr_net::Driver,
        flestr_core::PeerKeys,
        crate::ReceiverProcess,
    )> {
        if self.receiver.borrow().upgrade().is_some() {
            return Err(Error::rejected("previous receiver still owned"));
        }
        let (driver, keys, process) = host(crate::connect(
            &self.ssh,
            self.config.clone(),
            &run.id,
            0,
            lifetime,
        ))?;
        *self.receiver.borrow_mut() = Rc::downgrade(&process.1);
        Ok((driver, keys, process))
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
    inner: RefCell<Recorder>,
    receiver: Rc<ReceiverSession>,
}
impl Resource for RawRecording {
    type Props = RecorderSpec;
    type Inputs = (Ref<RemotePeer>, Ref<RunDirectory>);
    fn mount(p: &RecorderSpec, (peer, run): &Self::Inputs, a: &Access<'_>) -> HostResult<Self> {
        let peer = a.get(peer)?;
        let receiver = peer
            .receiver
            .borrow()
            .upgrade()
            .ok_or_else(|| Error::rejected("receiver not connected"))?;
        receiver.claim(&a.get(run)?.id)?;
        let recorder = host(Recorder::start(
            &peer.ssh,
            &receiver.run,
            p.seconds,
            p.max_bytes,
        ))?;
        Ok(Self {
            inner: RefCell::new(recorder),
            receiver,
        })
    }
    fn ready(
        &mut self,
        _: &RecorderSpec,
        _: &Self::Inputs,
        _: &Access<'_>,
    ) -> HostResult<Readiness> {
        host(
            self.inner
                .get_mut()
                .ready(std::time::Duration::from_secs(15)),
        )?;
        Ok(Readiness::Ready)
    }
    fn observe(&self, p: &RecorderSpec, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Health> {
        if let Some(status) = host(self.inner.borrow_mut().poll_exit())? {
            p.report.session.borrow_mut().completion.recorder_flush = Proof::Failed;
            return Err(Error::new(format!(
                "recorder exited before source seal: {status}"
            )));
        }
        Ok(Health::Current)
    }
    fn retire(
        &mut self,
        p: &RecorderSpec,
        _: &Self::Inputs,
        _: &Access<'_>,
    ) -> HostResult<Retirement> {
        let recorder = self.inner.get_mut();
        if p.report.closing().draining() {
            if !self.receiver.drained() {
                return Err(Error::new("receiver exit unconfirmed for this recorder"));
            }
            match recorder.finish() {
                Ok(()) => {
                    p.report.session.borrow_mut().completion.recorder_flush = Proof::Verified;
                    return Ok(Retirement::Ready);
                }
                Err(e) => p.report.media_failed(e),
            }
        }
        recorder.request_abort();
        p.report.session.borrow_mut().completion.recorder_flush = Proof::Unknown;
        Err(Error::new("remote recorder retirement unconfirmed"))
    }
}

/// Both owners acquire the same peer and run. A recorder starts after
/// ICE nomination and seals after receiver exit, so a borrow of the
/// receiver itself would reverse the required release direction.
pub struct RemoteOutput<P, R, U, L>(std::marker::PhantomData<fn() -> (P, R, U, L)>);
impl<P, R, U, L> Component for RemoteOutput<P, R, U, L>
where
    P: Resource<Props = EvidencePeer, Inputs = ()>,
    U: Resource,
    L: Resource<Inputs = (Option<Ref<P>>, Ref<U>)>,
    R: Resource<Props = RecorderSpec, Inputs = (Ref<P>, Ref<U>)>,
{
    type Props = (Ref<P>, Ref<U>, L::Props, RecorderSpec);
    type Output = (Ref<L>, Ref<R>);
    fn render(
        scope: &mut Scope<'_>,
        (peer, run, link, spec): Self::Props,
    ) -> HostResult<Self::Output> {
        let link = scope.resource::<L>("link", link, (Some(peer.clone()), run.clone()))?;
        let recorder = scope.resource::<R>("recording", spec, (peer, run))?;
        scope.require_ready(&recorder, &link)?;
        scope.require_retired(&recorder, &link)?;
        Ok((link, recorder))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receiver_evidence_is_single_use_and_bound_to_its_owner() -> HostResult<()> {
        let first = ReceiverSession::new("a");
        let replacement = ReceiverSession::new("b");
        assert!(first.claim("b").is_err());
        first.claim("a")?;
        assert!(first.claim("a").is_err());
        replacement.claim("b")?;
        replacement.finish().unwrap();
        replacement.abort(); // Drop after a successful finish
        assert!(replacement.drained());
        assert!(!first.drained());
        first.abort();
        assert!(first.finish().is_err());
        assert!(!first.drained());
        assert!(first.claim("a").is_err());
        Ok(())
    }
}
