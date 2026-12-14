//! Composition of the audited native media pipeline.
//! The host types parameterize effects, not the lifecycle algorithm.
use super::{JournalSpec, LinkSpec, SenderSpec, StreamSpec};
use splitcast_zero_capture_control::{Revocation, Stop};
use splitcast_zero_evidence::{Profile, Report};
use splitcast_zero_reactive::{AffineResource, Component, Consume, Watch, Ref, Resource, Result, Scope, Task};
use splitcast_zero_transport::components::{EvidencePeer, Mode, RecorderSpec};
use std::marker::PhantomData;

pub trait PipelineHosts: 'static {
    type Run: Resource<Props = Report, Inputs = ()>;
    type Journal: Resource<Props = JournalSpec, Inputs = Ref<Self::Run>>;
    type Peer: Resource<Props = EvidencePeer, Inputs = ()>;
    type ObsSetup: Resource;
    type Display: Resource<Props = (), Inputs = ()>;
    type Authorization: Resource<Props = Revocation, Inputs = Ref<Self::Run>>;
    type Epoch: Resource<Props = Stop, Inputs = Ref<Self::Authorization>>;
    type Serial: Resource<Props = Stop, Inputs = Ref<Self::Epoch>>;
    type Pool: Resource<Props = (), Inputs = Ref<Self::Display>>;
    type Source: Resource<
            Props = (Profile, Report),
            Inputs = (Ref<Self::Display>, Ref<Self::Epoch>, Ref<Self::Pool>),
        >;
    type Link: AffineResource<Props = LinkSpec, Inputs = (Option<Ref<Self::Peer>>, Ref<Self::Run>)>;
    type Recorder: Resource<Props = RecorderSpec, Inputs = (Ref<Self::Peer>, Ref<Self::Run>)>;
    type Production: Resource;
    type Sender: AffineResource<
            Props = SenderSpec,
            Inputs = (
                Ref<Self::Source>,
                Consume<Self::Link>,
                Ref<Self::Journal>,
                Ref<Self::Epoch>,
            ),
        >;
    type Audio: Resource<Props = Report, Inputs = (Consume<Self::Sender>, Ref<Self::Serial>)>;
    type Stream: Task<
            Props = StreamSpec,
            Output = (),
            Inputs = (
                Watch<Self::Audio>,
                Option<Watch<Self::Production>>,
                Option<Watch<Self::Recorder>>,
                Watch<Self::Link>,
                Ref<Self::Sender>,
                Ref<Self::Source>,
                Ref<Self::Epoch>,
                Ref<Self::Journal>,
            ),
        >;
}

#[derive(Clone, PartialEq, Eq)]
pub struct PipelineSpec {
    pub profile: Profile,
    pub seconds: u64,
    pub journal_records: u64,
    pub receiver_lifetime: u64,
    pub stop: Stop,
    pub report: Report,
}

/// A remote session requires a recorder. Production additionally requires
/// both preflight and output. The local branch holds no remote capabilities.
pub type RemoteSession<P, R, S, O> = (Ref<P>, Ref<R>, Option<(Ref<S>, Ref<O>)>);

/// Only the stream task escapes. Cross-component constraints refer to
/// published capabilities, not internal slot names or execution calls.
pub struct AuditedPipeline<B>(PhantomData<fn() -> B>);
impl<B: PipelineHosts> Component for AuditedPipeline<B> {
    type Props = (
        PipelineSpec,
        Ref<B::Run>,
        Ref<B::Authorization>,
        Ref<B::Epoch>,
        Option<RemoteSession<B::Peer, B::Recorder, B::ObsSetup, B::Production>>,
    );
    type Output = Ref<B::Stream>;

    fn render(
        scope: &mut Scope<'_>,
        (p, run, auth, epoch, remote): Self::Props,
    ) -> Result<Self::Output> {
        let mode = if remote.is_some() { Mode::Remote } else { Mode::Loopback };
        let journal = scope.resource::<B::Journal>(
            "journal",
            JournalSpec {
                records: p.journal_records,
                profile: p.profile,
                report: p.report.clone(),
            },
            run.clone(),
        )?;
        let display = scope.resource::<B::Display>("display", (), ())?;
        let device = scope.resource::<B::Serial>("device", p.stop, epoch.clone())?;
        let pool = scope.resource::<B::Pool>("pool", (), display.clone())?;
        let source = scope.resource::<B::Source>(
            "source",
            (p.profile, p.report.clone()),
            (display.clone(), epoch.clone(), pool.clone()),
        )?;
        let link = scope.resource::<B::Link>(
            "link",
            LinkSpec {
                lifetime: p.receiver_lifetime,
                mode,
                report: p.report.clone(),
            },
            (remote.as_ref().map(|(peer, _, _)| peer.clone()), run.clone()),
        )?;
        let sender = scope.resource::<B::Sender>(
            "sender",
            SenderSpec {
                mode,
                profile: p.profile,
                stop: p.stop,
                report: p.report.clone(),
            },
            (
                source.clone(),
                Consume::new(link.clone()),
                journal.clone(),
                epoch.clone(),
            ),
        )?;
        let audio = scope.resource::<B::Audio>(
            "audio",
            p.report.clone(),
            (Consume::new(sender.clone()), device.clone()),
        )?;

        // Audited session policy: validate the output before authorizing
        // capture; finish media and recorders before sealing evidence.
        // These are temporal predicates, not native borrow dependencies.
        scope.require_ready(&display, &journal)?;
        scope.require_ready(&auth, &display)?;
        scope.require_ready(&pool, &device)?;
        scope.require_ready(&link, &source)?;
        scope.require_retired(&journal, &auth)?;
        scope.require_retired(&source, &link)?;
        let (recorder, production) = if let Some((peer, recorder, obs)) = remote {
            scope.require_ready(&peer, &journal)?;
            scope.require_ready(&display, &peer)?;
            scope.require_ready(&recorder, &link)?;
            scope.require_retired(&recorder, &link)?;
            scope.require_retired(&source, &recorder)?;
            let production = if let Some((preflight, output)) = obs {
                scope.require_ready(&display, &preflight)?;
                scope.require_ready(&output, &recorder)?;
                scope.require_ready(&sender, &output)?;
                scope.require_retired(&output, &journal)?;
                Some(output)
            } else {
                scope.require_ready(&sender, &recorder)?;
                None
            };
            (Some(recorder), production)
        } else {
            (None, None)
        };

        scope.resource::<B::Stream>(
            "stream",
            StreamSpec {
                mode,
                profile: p.profile,
                seconds: p.seconds,
                stop: p.stop,
                report: p.report,
            },
            (
                Watch::new(audio), production.map(Watch::new), recorder.map(Watch::new),
                Watch::new(link), sender, source, epoch, journal,
            ),
        )
    }
}
