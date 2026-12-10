//! Local OBS authorization for an externally owned OBS instance.
//! No OBS start, output start, scene mutation, or automatic rearm.
use anyhow::{Result, ensure};
use splitcast_zero_capture_control::{CaptureComponent, Revocation, Stop, Watch, WatchSpec};
use splitcast_zero_evidence::{Report, Profile, lifecycle::Proof, write_status};
use splitcast_zero_reactive::{App, Ref, Scope, State, Status};
use std::{sync::atomic::AtomicBool, time::Duration};

use super::bindings::{Bindings, Native};

pub(super) fn desired<B: Bindings>(scope: &mut Scope<'_>, report: &Report, revocation: &Revocation,
    seconds: u64, stop: Stop) -> splitcast_zero_reactive::Result<Ref<Watch<B::Epoch>>> {
    let run = scope.resource::<B::Run>("run", report.clone(), ())?;
    let (_, epoch) = scope.component::<CaptureComponent<B::Authorization, B::Epoch, B::Run>>(
        "capture", (run, revocation.clone(), stop))?;
    scope.resource::<Watch<B::Epoch>>("local-view", WatchSpec { seconds, stop }, epoch)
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
        if enabled { desired::<Native>(scope, &report, &revocation, seconds, Stop(stop)).map(Some) } else { Ok(None) }
    });
    let result = (|| -> Result<()> {
        while let Status::Pending(_) = app.settle(32)? {
            std::thread::sleep(Duration::from_millis(50));
        }
        println!("ZC_LOCAL_OBS_AUTHORIZED; use the existing private OBS capture source");
        let view = app.output().and_then(Option::as_ref).cloned().ok_or_else(|| anyhow::anyhow!("local view unavailable"))?;
        app.run_task(&view)?;
        Ok(())
    })();
    if let Err(error) = &result { report.fail("media", error); }
    active.set(false);
    if app.runtime().fault().is_none() {
        if let Err(error) = app.settle(32) { report.fail("runtime", error); }
    }
    let shutdown = app.shutdown();
    if !matches!(shutdown, Ok(Status::Stable)) || !app.runtime().retirement_certified() {
        revocation.emergency();
        report.fail("runtime", "local capture retirement incomplete");
    }
    super::report::capture_receipt(&report, &revocation);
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
