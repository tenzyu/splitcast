//! Pure desired state. Tuple order is not execution order.
use super::{Request, bindings::Bindings, resources::{
    evidence::JournalSpec, recording::RecorderSpec, sender::SenderSpec,
    stream::StreamSpec, transport::LinkSpec,
}};
use splitcast_zero_reactive::Desired;

pub(super) fn desired<B: Bindings>(request: &Request) -> impl Desired {
    let Request { config, stop, report, revocation, evidence_peer } = request;
    let budget = config.budget;

    let (run, journal) = (B::RUN, B::JOURNAL);
    let peer = B::PEER.when(config.remote());
    let obs_setup = B::OBS_SETUP.when(config.production_backend.is_some());
    let (display, authorization, epoch, device) =
        (B::DISPLAY, B::AUTHORIZATION, B::EPOCH, B::SERIAL);
    let (source, link, sender, audio, stream) =
        (B::SOURCE, B::LINK, B::SENDER, B::AUDIO, B::STREAM);
    let recorder = B::RECORDER.when(config.remote());
    let production = B::PRODUCTION.when(config.production_backend.is_some());

    (
        // Evidence identity and writer have independent lifetimes.
        (
            run.with(report, ()).retire_after(peer),
            journal.with(&JournalSpec {
                records: budget.journal_records,
                profile: budget.profile,
                report: report.clone(),
            }, run).retire_after(authorization),
        ),
        // Remote and OBS preflight exist only for the selected output.
        (
            peer.map(|p| p.with(evidence_peer, ())
                .start_after(journal).retire_after(journal).retire_after(display)),
            obs_setup.zip(peer).zip(config.production_backend).map(|((setup, peer), backend)|
                setup.with(&(backend, budget.seconds), peer)),
        ),
        // Local capture and GPU resources.
        (
            display.with(&(), ()).start_after(journal).start_after(peer)
                .start_after(obs_setup).retire_after(authorization),
            authorization.with(&(report.clone(), revocation.clone()), run).start_after(display),
            epoch.with(stop, authorization).retire_after(device),
            device.with(stop, authorization).start_after(epoch).retire_after(source),
            source.with(&(budget.profile, report.clone()), (display, epoch))
                .start_after(device).retire_after(link).retire_after(recorder),
        ),
        // Output resources.
        (
            link.with(&LinkSpec {
                lifetime: budget.receiver_lifetime(),
                mode: config.mode,
                report: report.clone(),
            }, (peer, run)).start_after(source),
            recorder.zip(peer).map(|(recorder, peer)| recorder.with(&RecorderSpec {
                seconds: budget.seconds,
                max_bytes: budget.recording_bytes,
                report: report.clone(),
            }, (peer, run)).start_after(link).retire_after(link)),
            production.zip(peer).zip(obs_setup).map(|((production, peer), setup)|
                production.with(&(budget.seconds, report.clone()), (peer, run, setup))
                    .start_after(recorder).retire_after(journal)),
        ),
        // Foreground work borrows only declared dependencies.
        (
            sender.with(&SenderSpec {
                mode: config.mode,
                profile: budget.profile,
                stop: *stop,
                report: report.clone(),
            }, (source, link.consume(), journal, epoch))
                .start_after(recorder).start_after(production),
            audio.with(report, (sender, device)),
            stream.with(&StreamSpec {
                config: *config,
                stop: *stop,
                report: report.clone(),
            }, (audio, production, recorder, link, sender, source, epoch, journal)),
        ),
    )
}
