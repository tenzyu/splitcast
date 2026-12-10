//! Product-specific composition. All native lifecycle contracts live in
//! their domain or adapter components.
use super::{Request, bindings::Bindings};
use splitcast_zero_capture_control::CaptureComponent;
use splitcast_zero_flestr::components::{AuditedPipeline, PipelineSpec};
use splitcast_zero_transport::components::{RemoteOutput, RecorderSpec};
use splitcast_zero_obs_production::RemoteObs;
use splitcast_zero_reactive::{Ref, Result, Scope};

pub(super) fn desired<B: Bindings>(scope: &mut Scope<'_>, request: &Request) -> Result<Ref<B::Stream>> {
    let Request { config, stop, report, revocation, evidence_peer } = request;
    let budget = config.budget;
    let run = scope.resource::<B::Run>("run", report.clone(), ())?;
    let (authority, epoch) = scope.component::<CaptureComponent<B::Authorization, B::Epoch, B::Run>>(
        "capture", (run.clone(), revocation.clone(), *stop))?;
    let (peer, recording) = scope.component::<RemoteOutput<B::Peer, B::Recorder, B::Run>>(
        "remote", (config.remote(), evidence_peer.clone(), run.clone(), RecorderSpec {
            seconds: budget.seconds, max_bytes: budget.recording_bytes, report: report.clone(),
        }))?;
    let (preflight, output) = scope.component::<RemoteObs<B::Peer, B::Run, B::ObsSetup, B::Production>>(
        "obs", (config.production_backend, peer.clone(), run.clone(), budget.seconds, report.clone()))?;

    scope.component::<AuditedPipeline<B>>("media", (PipelineSpec {
        mode: config.mode, profile: budget.profile, seconds: budget.seconds,
        journal_records: budget.journal_records, receiver_lifetime: budget.receiver_lifetime(),
        stop: *stop, report: report.clone(),
    }, run, authority, epoch, peer, recording, preflight, output))
}
