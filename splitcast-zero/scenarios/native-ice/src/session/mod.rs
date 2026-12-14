//! Foreground session application. The generic runtime owns the entire
//! native resource graph; this entrypoint only changes desired intent.
mod bindings;
mod config;
mod desired;
mod local;
pub use local::run_local;
mod report;

pub use config::{MAX_SECONDS, MAX_PRODUCT_SECONDS, Mode, Profile};
use config::{Budget, Config, Stop};
use report::Report;
use splitcast_zero_capture_control::Revocation;
use splitcast_zero_transport::components::EvidencePeer;
use bindings::Native;
pub use splitcast_zero_obs_production::ProductionBackend;
use splitcast_zero_reactive::{App, State, Status};
use std::{sync::atomic::AtomicBool, time::Duration};
use anyhow::{Result, ensure};

struct Request {
    config: Config,
    stop: Stop,
    report: Report,
    revocation: Revocation,
    evidence_peer: EvidencePeer,
}
impl Request {
    #[cfg(test)]
    fn new(config: Config, stop: Stop) -> Self { Self::prepare(config, stop).0 }
    fn prepare(config: Config, stop: Stop) -> (Self, splitcast_zero_evidence::DrainPermit) {
        let (report, permit) = Report::prepare(config.output.remote(), config.output.production());
        (Self { config, stop, report,
            revocation: Revocation::default(), evidence_peer: EvidencePeer::default() }, permit)
    }
}

pub fn run(profile: Profile, mode: Mode, seconds: u64, production_backend: Option<ProductionBackend>, stop: &'static AtomicBool) -> Result<()> {
    ensure!(std::env::var("ZC_ISOLATED_PROBE").as_deref()==Ok("1"), "isolated test only");
    ensure!(!cfg!(debug_assertions), "physical session requires --release");
    let output = config::Output::new(mode, production_backend)?;
    let (request, drain) = Request::prepare(Config { budget: Budget::for_profile(profile, seconds)?, output }, Stop(stop));

    let (result, retired) = foreground(&request.report, drain, &request.revocation,
        |scope| desired::desired::<Native>(scope, &request), || {});
    report::finish(&request.report, request.config, request.stop, &request.evidence_peer, retired, result)
}

/// Shared foreground policy for both products. The task never receives
/// admission authority. Failures still flow through retirement and reporting.
fn foreground<T: splitcast_zero_reactive::Task<Output = ()>>(
    report: &Report,
    drain: splitcast_zero_evidence::DrainPermit,
    revocation: &Revocation,
    desired: impl Fn(&mut splitcast_zero_reactive::Scope<'_>)
        -> splitcast_zero_reactive::Result<splitcast_zero_reactive::Ref<T>>,
    on_ready: impl FnOnce(),
) -> (Result<()>, bool) {
    let streaming = State::new(true);
    let mut app = App::new(|scope| {
        let enabled = scope.read(&streaming);
        if enabled { desired(scope).map(Some) } else { Ok(None) }
    });

    let result = (|| -> Result<()> {
        while let Status::Pending(_) = app.settle(32)? {
            std::thread::sleep(Duration::from_millis(50));
        }
        let task = app.output().and_then(Option::as_ref).cloned().ok_or_else(|| anyhow::anyhow!("foreground task unavailable"))?;
        on_ready();
        app.run_task(&task)?;
        Ok(())
    })();
    match &result {
        Ok(()) => drain.admit(),
        Err(e) => report.media_failed(format!("{e:#}")),
    }

    streaming.set(false);
    if app.runtime().fault().is_none() {
        match app.settle(32) {
            Ok(Status::Stable) => {},
            Ok(Status::Pending(k)) => report.runtime_failed(format!("retirement pending: {k}")),
            Err(e) => report.runtime_failed(e),
        }
    }
    match app.shutdown() {
        Ok(Status::Stable) => {},
        Ok(Status::Pending(k)) => report.runtime_failed(format!("shutdown pending: {k}")),
        Err(e) => report.runtime_failed(e),
    }
    let retired = app.runtime().retirement_certified();
    if !retired {
        revocation.emergency();
        report.runtime_failed("unretired dependency closure quarantined until process exit");
    }
    report::capture_receipt(report, revocation);
    (result, retired)
}

#[cfg(test)]
mod tests;
