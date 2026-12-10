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
    fn new(config: Config, stop: Stop) -> Self {
        Self { config, stop, report: Report::new(config.remote(), config.production_backend.is_some()),
            revocation: Revocation::default(), evidence_peer: EvidencePeer::default() }
    }
}

pub fn run(profile: Profile, mode: Mode, seconds: u64, production_backend: Option<ProductionBackend>, stop: &'static AtomicBool) -> Result<()> {
    ensure!(std::env::var("ZC_ISOLATED_PROBE").as_deref()==Ok("1"), "isolated test only");
    ensure!(!cfg!(debug_assertions), "physical session requires --release");
    ensure!(mode == Mode::Remote || production_backend.is_none(), "production requires remote receiver");
    let request = Request::new(Config { budget: Budget::for_profile(profile, seconds)?, mode, production_backend }, Stop(stop));

    let streaming = State::new(true);
    let mut app = App::new(|scope| {
        let enabled = scope.read(&streaming);
        if enabled { desired::desired::<Native>(scope, &request).map(Some) } else { Ok(None) }
    });

    let result = (|| -> Result<()> {
        while let Status::Pending(_) = app.settle(32)? {
            std::thread::sleep(Duration::from_millis(50));
        }
        let stream = app.output().and_then(Option::as_ref).cloned().ok_or_else(|| anyhow::anyhow!("stream unavailable"))?;
        app.run_task(&stream)?;
        Ok(())
    })();
    if let Err(e) = &result { request.report.fail("media", format!("{e:#}")); }
    request.report.graceful.set(result.is_ok());

    streaming.set(false);
    if app.runtime().fault().is_none() {
        match app.settle(32) {
            Ok(Status::Stable) => {},
            Ok(Status::Pending(k)) => request.report.fail("runtime", format!("retirement pending: {k}")),
            Err(e) => request.report.fail("runtime", e),
        }
    }
    match app.shutdown() {
        Ok(Status::Stable) => {},
        Ok(Status::Pending(k)) => request.report.fail("runtime", format!("shutdown pending: {k}")),
        Err(e) => request.report.fail("runtime", e),
    }
    let retired = app.runtime().retirement_certified();
    if !retired {
        request.revocation.emergency();
        request.report.fail("runtime", "unretired dependency closure quarantined until process exit");
    }
    report::capture_receipt(&request.report, &request.revocation);
    report::finish(&request.report, request.config, request.stop, &request.evidence_peer, retired, result)
}

#[cfg(test)]
mod tests;
