//! Capture-host adapter for the receiver-local OBS process.
mod remote;
pub use remote::ProductionBackend;
use remote::{Production, ProductionConfig};
use splitcast_zero_evidence::{HostResult, Report, RunDirectory, host, lifecycle::Proof};
use splitcast_zero_reactive::{Access, Component, Error, Health, Ref, Resource, Retirement, Scope};
use splitcast_zero_transport::components::RemotePeer;
use std::cell::RefCell;

/// Validates optional OBS requirements before capture authorization. The
/// transport peer does not know that OBS exists.
pub struct ObsSetup(ProductionConfig);
impl Resource for ObsSetup {
    type Props = (ProductionBackend, u64);
    type Inputs = Ref<RemotePeer>;
    fn mount(
        (backend, seconds): &Self::Props,
        peer: &Self::Inputs,
        a: &Access<'_>,
    ) -> HostResult<Self> {
        Ok(Self(host(ProductionConfig::resolve(
            &a.get(peer)?.ssh,
            *backend,
            *seconds,
        ))?))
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

pub struct ObsProduction {
    inner: RefCell<Option<Production>>,
}
impl Resource for ObsProduction {
    type Props = (u64, Report);
    type Inputs = (Ref<RemotePeer>, Ref<RunDirectory>, Ref<ObsSetup>);
    fn mount(
        (seconds, report): &Self::Props,
        (peer, run, setup): &Self::Inputs,
        a: &Access<'_>,
    ) -> HostResult<Self> {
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
        Ok(Self {
            inner: RefCell::new(child),
        })
    }
    fn observe(
        &self,
        (_, report): &Self::Props,
        _: &Self::Inputs,
        _: &Access<'_>,
    ) -> HostResult<Health> {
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
    fn retire(
        &mut self,
        (_, report): &Self::Props,
        _: &Self::Inputs,
        _: &Access<'_>,
    ) -> HostResult<Retirement> {
        // Production survives the source and journal, including capture
        // authorization release; its own decoder/hash has a separate receipt.
        if let Some(child) = self.inner.get_mut().as_mut() {
            if report.graceful.get()
                && report.media_ok()
                && report.auth_ok()
                && report.session.borrow().completion.production_flush != Proof::Failed
            {
                match child.finish() {
                    Ok(()) => {
                        report.session.borrow_mut().completion.production_flush = Proof::Verified;
                        return Ok(Retirement::Ready);
                    }
                    Err(e) => report.fail("production", e),
                }
            }
            child.request_abort();
            report.session.borrow_mut().completion.production_flush = Proof::Unknown;
            return Err(Error::new("remote OBS retirement unconfirmed"));
        }
        Ok(Retirement::Ready)
    }
}

/// Optional OBS output; no knowledge of the media sender or its slots.
pub struct RemoteObs<P, U, S, O>(std::marker::PhantomData<fn() -> (P, U, S, O)>);
impl<P, U, S, O> Component for RemoteObs<P, U, S, O>
where
    P: Resource,
    U: Resource,
    S: Resource<Props = (ProductionBackend, u64), Inputs = Ref<P>>,
    O: Resource<Props = (u64, Report), Inputs = (Ref<P>, Ref<U>, Ref<S>)>,
{
    type Props = (
        Option<ProductionBackend>,
        Option<Ref<P>>,
        Ref<U>,
        u64,
        Report,
    );
    type Output = (Option<Ref<S>>, Option<Ref<O>>);
    fn render(
        scope: &mut Scope<'_>,
        (backend, peer, run, seconds, report): Self::Props,
    ) -> HostResult<Self::Output> {
        let Some(backend) = backend else {
            return Ok((None, None));
        };
        let peer = peer.ok_or_else(|| Error::new("OBS output requires remote peer"))?;
        let setup = scope.resource::<S>("preflight", (backend, seconds), peer.clone())?;
        let output =
            scope.resource::<O>("output", (seconds, report), (peer, run, setup.clone()))?;
        Ok((Some(setup), Some(output)))
    }
}
