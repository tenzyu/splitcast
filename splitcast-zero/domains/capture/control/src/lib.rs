mod launcher;
use launcher::Capture;
use splitcast_zero_evidence::{RunDirectory, Report, host, HostResult, lifecycle::Proof};
use splitcast_zero_capture_lease::Epoch;
use splitcast_zero_reactive::{Access, Error, Health, Readiness, Ref, Resource, Retirement, Slot, Node};
use std::{sync::atomic::AtomicBool, cell::RefCell, rc::{Rc, Weak}, sync::Arc, time::{Duration, Instant}};

pub struct Authorization {
    capture: Rc<RefCell<Capture>>,
}
impl Authorization {
    pub fn process_group(&self) -> u32 { self.capture.borrow().process_group() }
}
impl Resource for Authorization {
    type Props = (Report, Revocation);
    type Inputs = Ref<RunDirectory>;
    fn mount(p: &Self::Props, run: &Self::Inputs, a: &Access<'_>) -> HostResult<Self> {
        let capture = Rc::new(RefCell::new(host(Capture::launch(&a.get(run)?.root))?));
        p.1.register(&capture);
        Ok(Self { capture })
    }
    fn retire(&mut self, (report, _): &Self::Props, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Retirement> {
        let result = self.capture.borrow_mut().release();
        report.session.borrow_mut().completion.authorization_released =
            if result.is_ok() { Proof::Verified } else { Proof::Unknown };
        if let Err(e) = result {
            report.fail("authorization", &e);
            return Err(Error::new(e.to_string()));
        }
        Ok(Retirement::Ready)
    }
}

pub struct AuthorizedEpoch {
    epoch: Option<Arc<Epoch>>,
    deadline: Instant,
}
impl AuthorizedEpoch {
    pub fn epoch(&self) -> HostResult<&Arc<Epoch>> {
        self.epoch.as_ref().ok_or_else(|| Error::new("epoch is not ready"))
    }
}
impl Resource for AuthorizedEpoch {
    type Props = Stop;
    type Inputs = Ref<Authorization>;
    fn mount(_: &Stop, capture: &Self::Inputs, a: &Access<'_>) -> HostResult<Self> {
        a.get(capture)?;
        println!("Start the isolated fullscreen replay/menu in osu!; waiting for an eligible source.");
        Ok(Self { epoch: None, deadline: Instant::now() + Duration::from_secs(90) })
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

/// Weak authority: a retained GPU dependency closure may not prevent capture
/// revocation. This capability cannot own or keep a Capture alive.
#[derive(Clone, Default)]
pub struct Revocation(Rc<RefCell<Weak<RefCell<Capture>>>>);
impl PartialEq for Revocation { fn eq(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) } }
impl Eq for Revocation {}
impl Revocation {
    fn register(&self, capture: &Rc<RefCell<Capture>>) { *self.0.borrow_mut() = Rc::downgrade(capture); }
    pub fn emergency(&self, report: &Report) {
        if let Some(capture) = self.0.borrow().upgrade() {
            match capture.try_borrow_mut() {
                Ok(mut capture) => {
                    let result = capture.release();
                    report.session.borrow_mut().completion.authorization_released =
                        if result.is_ok() { Proof::Verified } else { Proof::Unknown };
                    if let Err(e) = result { report.fail("authorization", e); }
                }
                Err(_) => report.fail("authorization", "emergency revocation unavailable: owner borrowed"),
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

/// The common capture declaration. Callers supply only external ordering
/// constraints; all ownership dependencies are declared here. Generic hosts
/// allow the same declaration to be exercised with fault-injection fixtures.
pub fn capture<A, E, R>(
    run: Slot<R>, authorization: Slot<A>, epoch: Slot<E>,
    report: &Report, revocation: &Revocation, stop: Stop,
) -> (Node<A, Slot<R>>, Node<E, Slot<A>>)
where
    R: Resource,
    A: Resource<Props = (Report, Revocation), Inputs = Ref<R>>,
    E: Resource<Props = Stop, Inputs = Ref<A>>,
{
    (authorization.with(&(report.clone(), revocation.clone()), run),
     epoch.with(&stop, authorization))
}
