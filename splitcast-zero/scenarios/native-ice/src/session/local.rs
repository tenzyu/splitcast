//! Local OBS authorization for an externally owned OBS instance.
//! No OBS start, output start, scene mutation, or automatic rearm.
use anyhow::{Result, ensure};
use splitcast_zero_capture_control::{capture, Revocation, Stop};
use splitcast_zero_evidence::{Report, Profile, lifecycle::Proof, write_status};
use splitcast_zero_reactive::{App, Access, Desired, Ref, Resource, Retirement, Slot, State, Status, Task};
use std::{sync::atomic::{AtomicBool, Ordering}, time::{Duration, Instant}};

use super::bindings::{Bindings, Native};

#[derive(Clone, Copy, PartialEq, Eq)]
struct ViewSpec { seconds: u64, stop: Stop }
struct View<E: Resource>(std::marker::PhantomData<E>);
impl<E: Resource> Resource for View<E> {
    type Props = ViewSpec;
    type Inputs = Ref<E>;
    fn mount(_: &ViewSpec, _: &Self::Inputs, _: &Access<'_>) -> splitcast_zero_reactive::Result<Self> { Ok(Self(std::marker::PhantomData)) }
    fn retire(&mut self, _: &ViewSpec, _: &Self::Inputs, _: &Access<'_>) -> splitcast_zero_reactive::Result<Retirement> { Ok(Retirement::Ready) }
}
impl<E: Resource> Task for View<E> {
    type Output = ();
    fn run(&mut self, p: &ViewSpec, _: &Self::Inputs, a: &Access<'_>) -> splitcast_zero_reactive::Result<()> {
        let deadline = Instant::now() + Duration::from_secs(p.seconds);
        while !p.stop.0.load(Ordering::Relaxed) && Instant::now() < deadline {
            a.check_dependencies()?;
            std::thread::sleep(Duration::from_millis(50));
        }
        // No claim about OBS rendering, recording, or GPU pin retirement.
        Ok(())
    }
}

pub(super) fn desired<B: Bindings>(report: &Report, revocation: &Revocation, seconds: u64, stop: Stop) -> impl Desired {
    let (authorization, epoch) = capture(B::RUN, B::AUTHORIZATION, B::EPOCH, report, revocation, stop);
    (B::RUN.with(report, ()), authorization, epoch,
     Slot::<View<B::Epoch>>::new("local-view").with(&ViewSpec { seconds, stop }, B::EPOCH))
}

pub fn run_local(profile: Profile, seconds: u64, stop: &'static AtomicBool) -> Result<()> {
    ensure!(std::env::var("ZC_ISOLATED_PROBE").as_deref() == Ok("1"), "isolated test only");
    ensure!(!cfg!(debug_assertions), "physical session requires --release");
    ensure!((3..=profile.max_seconds()).contains(&seconds), "duration outside profile bound");
    let report = Report::new(false, false);
    let revocation = Revocation::default();
    let active = State::new(true);
    let mut app = App::new(|scope| {
        let enabled = scope.read(&active);
        scope.declare(enabled.then(|| desired::<Native>(&report, &revocation, seconds, Stop(stop))))
    });
    let result = (|| -> Result<()> {
        while let Status::Pending(_) = app.settle(32)? {
            std::thread::sleep(Duration::from_millis(50));
        }
        println!("ZC_LOCAL_OBS_AUTHORIZED; use the existing private OBS capture source");
        app.run_slot(Slot::<View<<Native as Bindings>::Epoch>>::new("local-view"))?;
        Ok(())
    })();
    if let Err(error) = &result { report.fail("media", error); }
    active.set(false);
    if app.runtime().fault().is_none() {
        if let Err(error) = app.settle(32) { report.fail("runtime", error); }
    }
    let shutdown = app.shutdown();
    if !matches!(shutdown, Ok(Status::Stable)) || app.runtime().mounted_len() != 0 {
        revocation.emergency(&report);
        report.fail("runtime", "local capture retirement incomplete");
    }
    let released = report.session.borrow().completion.authorization_released == Proof::Verified;
    if let Ok((run_id, dir)) = report.identity() {
        let status = serde_json::json!({
            "schema": 1, "scope": "local-obs-authorization", "run_id": run_id,
            "authorization_released": released, "obs_output_verified": false,
            "physical_acceptance": "unverified"
        });
        write_status(&dir, &status)?;
        println!("ZC_LOCAL_OBS_STATUS {status}");
    }
    result?;
    ensure!(released && report.media_ok() && report.auth_ok(), "local OBS authorization not cleanly retired");
    Ok(())
}
