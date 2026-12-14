mod launcher;
use launcher::Capture;
use splitcast_zero_evidence::{RunDirectory, host, HostResult};
use splitcast_zero_capture_lease::Epoch;
use splitcast_zero_reactive::{Access, Component, Error, ExclusiveKey, Health, Readiness, Ref, Resource, Retirement, Scope, Task};
use std::{sync::atomic::{AtomicBool, Ordering}, cell::{Cell, RefCell}, marker::PhantomData, rc::{Rc, Weak}, sync::Arc, time::{Duration, Instant}};

pub struct Authorization {
    capture: Rc<RefCell<Capture>>,
}
impl Authorization {
    pub fn process_group(&self) -> u32 { self.capture.borrow().process_group() }
}
impl Resource for Authorization {
    type Props = Revocation;
    type Inputs = Ref<RunDirectory>;
    fn exclusive(_: &Revocation) -> Option<ExclusiveKey> { Some(ExclusiveKey::of::<Self>(0)) }
    fn mount(p: &Self::Props, run: &Self::Inputs, a: &Access<'_>) -> HostResult<Self> {
        let directory = &a.get(run)?.root;
        // A consent capability is one-shot, even if launch fails.
        p.claim()?;
        let capture = Rc::new(RefCell::new(host(Capture::launch(directory))?));
        p.register(&capture);
        Ok(Self { capture })
    }
    fn retire(&mut self, authority: &Self::Props, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Retirement> {
        let result = self.capture.borrow_mut().release();
        authority.record(&result);
        host(result)?;
        Ok(Retirement::Ready)
    }
}

pub struct AuthorizedEpoch {
    epoch: Option<Arc<Epoch>>,
    deadline: Instant,
    process_group: u32,
}
impl AuthorizedEpoch {
    pub fn process_group(&self) -> HostResult<u32> {
        if !self.epoch()?.is_current() { return Err(Error::new("source epoch revoked")); }
        Ok(self.process_group)
    }
    pub fn epoch(&self) -> HostResult<&Arc<Epoch>> {
        self.epoch.as_ref().ok_or_else(|| Error::new("epoch is not ready"))
    }
}
impl Resource for AuthorizedEpoch {
    type Props = Stop;
    type Inputs = Ref<Authorization>;
    fn mount(_: &Stop, capture: &Self::Inputs, a: &Access<'_>) -> HostResult<Self> {
        let process_group = a.get(capture)?.process_group();
        println!("Start the isolated fullscreen replay/menu in osu!; waiting for an eligible source.");
        Ok(Self { epoch: None, deadline: Instant::now() + Duration::from_secs(90), process_group })
    }
    fn ready(&mut self, stop: &Stop, authorization: &Self::Inputs, a: &Access<'_>) -> HostResult<Readiness> {
        if self.epoch.is_some() { return Ok(Readiness::Ready); }
        self.epoch = host(a.get(authorization)?.capture.borrow_mut().observe_ready(stop.0))?;
        if self.epoch.is_some() { return Ok(Readiness::Ready); }
        if Instant::now() >= self.deadline { return Err(Error::new("capture source readiness deadline")); }
        Ok(Readiness::Pending)
    }
    fn observe(&self, _: &Self::Props, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Health> {
        if self.epoch()?.is_current() { Ok(Health::Current) }
        else { Err(Error::new("source epoch revoked; isolated session is terminal")) }
    }
    fn retire(&mut self, _: &Self::Props, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Retirement> { Ok(Retirement::Ready) }
}

/// The capture owner is the only publisher of this release receipt.
/// A later confirmed release cannot erase an earlier failure.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReleaseReceipt {
    pub released: bool,
    pub failure: Option<String>,
}
#[derive(Default)]
struct Authority {
    claimed: Cell<bool>,
    capture: RefCell<Weak<RefCell<Capture>>>,
    receipt: RefCell<ReleaseReceipt>,
}
/// One-shot authorization and weak emergency revocation capability.
#[derive(Clone, Default)]
pub struct Revocation(Rc<Authority>);
impl PartialEq for Revocation { fn eq(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) } }
impl Eq for Revocation {}
impl Revocation {
    fn claim(&self) -> HostResult<()> {
        if self.0.claimed.replace(true) {
            return Err(Error::rejected("authorization capability already used"));
        }
        Ok(())
    }
    fn register(&self, capture: &Rc<RefCell<Capture>>) {
        *self.0.capture.borrow_mut() = Rc::downgrade(capture);
    }
    fn record(&self, result: &anyhow::Result<()>) {
        let mut receipt = self.0.receipt.borrow_mut();
        receipt.released = result.is_ok();
        if let Err(error) = result {
            let message = error.to_string();
            if let Some(failure) = &mut receipt.failure {
                failure.push_str("; ");
                failure.push_str(&message);
            } else {
                receipt.failure = Some(message);
            }
        }
    }
    pub fn receipt(&self) -> ReleaseReceipt { self.0.receipt.borrow().clone() }
    pub fn emergency(&self) {
        if let Some(capture) = self.0.capture.borrow().upgrade() {
            match capture.try_borrow_mut() {
                Ok(mut capture) => self.record(&capture.release()),
                Err(_) => self.record(&Err(anyhow::anyhow!("emergency revocation unavailable: owner borrowed"))),
            }
        }
    }
}

#[derive(Clone, Copy)]
pub struct Stop(pub &'static AtomicBool);
impl PartialEq for Stop {
    fn eq(&self, other: &Self) -> bool { std::ptr::eq(self.0, other.0) }
}
impl Eq for Stop {}

/// A scoped declaration exports only authority and ready-source capabilities.
/// Slot identities and ownership relations are private to this component.
pub struct CaptureComponent<A, E, R>(PhantomData<fn() -> (A,E,R)>);
impl<A, E, R> Component for CaptureComponent<A,E,R>
where
    R: Resource,
    A: Resource<Props = Revocation, Inputs = Ref<R>>,
    E: Resource<Props = Stop, Inputs = Ref<A>>,
{
    type Props = (Ref<R>, Revocation, Stop);
    type Output = (Ref<A>, Ref<E>);

    fn render(scope: &mut Scope<'_>, (run, authority, stop): Self::Props)
        -> HostResult<Self::Output>
    {
        let authorization = scope.resource::<A>("authorization", authority, run)?;
        let epoch = scope.resource::<E>("epoch", stop, authorization.clone())?;
        Ok((authorization, epoch))
    }
}

/// Hold a ready capture generation for a bounded local-consumer horizon.
/// No OBS process, scene or output is owned by this operation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct WatchSpec { pub seconds: u64, pub stop: Stop }
pub struct Watch<E: Resource>(PhantomData<E>);
impl<E: Resource> Resource for Watch<E> {
    type Props = WatchSpec;
    type Inputs = Ref<E>;
    fn mount(_: &WatchSpec, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Self> {
        Ok(Self(PhantomData))
    }
    fn retire(&mut self, _: &WatchSpec, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Retirement> {
        Ok(Retirement::Ready)
    }
}
impl<E: Resource> Task for Watch<E> {
    type Output = ();
    fn run(&mut self, p: &WatchSpec, _: &Self::Inputs, access: &Access<'_>) -> HostResult<()> {
        let deadline = Instant::now() + Duration::from_secs(p.seconds);
        while !p.stop.0.load(Ordering::Relaxed) && Instant::now() < deadline {
            access.check_dependencies()?;
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn authorization_is_single_use_and_failure_history_is_not_erased() {
        let authority = Revocation::default();
        assert!(!authority.receipt().released);
        authority.claim().unwrap();
        assert!(authority.clone().claim().is_err());
        authority.record(&Err(anyhow::anyhow!("unconfirmed")));
        assert!(!authority.receipt().released);
        authority.record(&Ok(()));
        assert!(authority.receipt().released);
        assert_eq!(authority.receipt().failure.as_deref(), Some("unconfirmed"));
        assert!(authority.claim().is_err());
    }
}
