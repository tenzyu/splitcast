//! Local OBS authorization for an externally owned OBS instance.
//! No OBS start, output start, scene mutation, or automatic rearm.
use anyhow::{Result, ensure};
use splitcast_zero_capture_control::{CaptureComponent, Revocation, Stop, Watch, WatchSpec};
use splitcast_zero_evidence::{Report, Profile, lifecycle::Proof, write_status};
use splitcast_zero_reactive::{Ref, Scope};
use std::sync::atomic::AtomicBool;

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
    let (report, drain) = Report::prepare(false, false);
    let revocation = Revocation::default();
    let (result, _) = super::foreground(&report, drain, &revocation,
        |scope| desired::<Native>(scope, &report, &revocation, seconds, Stop(stop)),
        || println!("ZC_LOCAL_OBS_AUTHORIZED; use the existing private OBS capture source"));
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
