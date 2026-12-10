//! Composition of the audited native media pipeline.
//! The host types parameterize effects, not the lifecycle algorithm.
use super::{JournalSpec, LinkSpec, SenderSpec, StreamSpec};
use splitcast_zero_capture_control::{Revocation, Stop};
use splitcast_zero_evidence::{Profile, Report};
use splitcast_zero_reactive::{Component, Consume, Ref, Resource, Result, Scope, Task};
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
    type Link: Resource<Props = LinkSpec, Inputs = (Option<Ref<Self::Peer>>, Ref<Self::Run>)>;
    type Recorder: Resource<Props = RecorderSpec, Inputs = (Ref<Self::Peer>, Ref<Self::Run>)>;
    type Production: Resource;
    type Sender: Resource<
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
                Ref<Self::Audio>,
                Option<Ref<Self::Production>>,
                Option<Ref<Self::Recorder>>,
                Ref<Self::Link>,
                Ref<Self::Sender>,
                Ref<Self::Source>,
                Ref<Self::Epoch>,
                Ref<Self::Journal>,
            ),
        >;
}

#[derive(Clone, PartialEq, Eq)]
pub struct PipelineSpec {
    pub mode: Mode,
    pub profile: Profile,
    pub seconds: u64,
    pub journal_records: u64,
    pub receiver_lifetime: u64,
    pub stop: Stop,
    pub report: Report,
}

/// Only the stream task escapes. Cross-component constraints refer to
/// published capabilities, not internal slot names or execution calls.
pub struct AuditedPipeline<B>(PhantomData<fn() -> B>);
impl<B: PipelineHosts> Component for AuditedPipeline<B> {
    type Props = (
        PipelineSpec,
        Ref<B::Run>,
        Ref<B::Authorization>,
        Ref<B::Epoch>,
        Option<Ref<B::Peer>>,
        Option<Ref<B::Recorder>>,
        Option<Ref<B::ObsSetup>>,
        Option<Ref<B::Production>>,
    );
    type Output = Ref<B::Stream>;

    fn render(
        scope: &mut Scope<'_>,
        (p, run, auth, epoch, peer, recorder, preflight, production): Self::Props,
    ) -> Result<Self::Output> {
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
                mode: p.mode,
                report: p.report.clone(),
            },
            (peer.clone(), run.clone()),
        )?;
        let sender = scope.resource::<B::Sender>(
            "sender",
            SenderSpec {
                mode: p.mode,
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
        if let Some(peer) = &peer {
            scope.require_ready(peer, &journal)?;
            scope.require_ready(&display, peer)?;
        }
        if let Some(preflight) = &preflight {
            scope.require_ready(&display, preflight)?;
        }
        if let Some(recorder) = &recorder {
            scope.require_ready(recorder, &link)?;
            if production.is_none() {
                scope.require_ready(&sender, recorder)?;
            }
            scope.require_retired(recorder, &link)?;
            scope.require_retired(&source, recorder)?;
            if let Some(production) = &production {
                scope.require_ready(production, recorder)?;
            }
        }
        if let Some(production) = &production {
            scope.require_ready(&sender, production)?;
            scope.require_retired(production, &journal)?;
        }

        scope.resource::<B::Stream>(
            "stream",
            StreamSpec {
                mode: p.mode,
                profile: p.profile,
                seconds: p.seconds,
                stop: p.stop,
                report: p.report,
            },
            (
                audio, production, recorder, link, sender, source, epoch, journal,
            ),
        )
    }
}
