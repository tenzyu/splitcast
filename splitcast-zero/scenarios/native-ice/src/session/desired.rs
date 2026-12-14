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
    let remote = match config.output {
        super::config::Output::Loopback => None,
        super::config::Output::Remote(backend) => {
            let (peer, recording) = scope.component::<RemoteOutput<B::Peer, B::Recorder, B::Run>>(
                "remote", (evidence_peer.clone(), run.clone(), RecorderSpec {
                    seconds: budget.seconds, max_bytes: budget.recording_bytes, report: report.clone(),
                }))?;
            let obs = backend.map(|backend| {
                scope.component::<RemoteObs<B::Peer, B::Run, B::ObsSetup, B::Production>>(
                    "obs", (backend, peer.clone(), run.clone(), budget.seconds, report.clone()))
            }).transpose()?;
            Some((peer, recording, obs))
        }
    };

    scope.component::<AuditedPipeline<B>>("media", (PipelineSpec {
        profile: budget.profile, seconds: budget.seconds,
        journal_records: budget.journal_records, receiver_lifetime: budget.receiver_lifetime(),
        stop: *stop, report: report.clone(),
    }, run, authority, epoch, remote))
}
