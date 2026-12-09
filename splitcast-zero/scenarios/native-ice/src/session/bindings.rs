//! Compile-time substitution for testing the actual desired graph.
use splitcast_zero_evidence::{Profile, Report, RunDirectory};
use splitcast_zero_capture_control::{Authorization, AuthorizedEpoch, Revocation, Stop};
use splitcast_zero_audio::{AudioTap, AudioDevice};
use splitcast_zero_transport::components::{RawRecording, RecorderSpec, RemotePeer, EvidencePeer};
use splitcast_zero_obs_production::{ObsProduction, ObsSetup, ProductionBackend};
use splitcast_zero_flestr::components::{JournalWriter, JournalSpec, ManagedSender, SenderSpec, Stream, StreamSpec, Link, LinkSpec, VaDisplay, VideoPool, VideoSource};
use splitcast_zero_reactive::{Consume, Ref, Resource, Slot, Task};

pub(super) trait Bindings: 'static {
    type Run: Resource<Props = Report, Inputs = ()>;
    type Journal: Resource<Props = JournalSpec, Inputs = Ref<Self::Run>>;
    type Peer: Resource<Props = EvidencePeer, Inputs = ()>;
    type ObsSetup: Resource<Props = (ProductionBackend, u64), Inputs = Ref<Self::Peer>>;
    type Display: Resource<Props = (), Inputs = ()>;
    type Authorization: Resource<Props = (Report, Revocation), Inputs = Ref<Self::Run>>;
    type Epoch: Resource<Props = Stop, Inputs = Ref<Self::Authorization>>;
    type Serial: Resource<Props = Stop, Inputs = Ref<Self::Authorization>>;
    type Pool: Resource<Props = (), Inputs = Ref<Self::Display>>;
    type Source: Resource<Props = (Profile, Report), Inputs = (Ref<Self::Display>, Ref<Self::Epoch>, Ref<Self::Pool>)>;
    type Link: Resource<Props = LinkSpec, Inputs = (Option<Ref<Self::Peer>>, Ref<Self::Run>)>;
    type Recorder: Resource<Props = RecorderSpec, Inputs = (Ref<Self::Peer>, Ref<Self::Run>)>;
    type Production: Resource<Props = (u64, Report), Inputs = (Ref<Self::Peer>, Ref<Self::Run>, Ref<Self::ObsSetup>)>;
    type Sender: Resource<Props = SenderSpec, Inputs = (Ref<Self::Source>, Consume<Self::Link>, Ref<Self::Journal>, Ref<Self::Epoch>)>;
    type Audio: Resource<Props = Report, Inputs = (Ref<Self::Sender>, Ref<Self::Serial>)>;
    type Stream: Task<Props = StreamSpec, Output = (), Inputs = (
        Ref<Self::Audio>, Option<Ref<Self::Production>>, Option<Ref<Self::Recorder>>, Ref<Self::Link>,
        Ref<Self::Sender>, Ref<Self::Source>, Ref<Self::Epoch>, Ref<Self::Journal>,
    )>;

    const RUN: Slot<Self::Run> = Slot::new("run");
    const JOURNAL: Slot<Self::Journal> = Slot::new("journal");
    const PEER: Slot<Self::Peer> = Slot::new("peer");
    const OBS_SETUP: Slot<Self::ObsSetup> = Slot::new("obs-setup");
    const DISPLAY: Slot<Self::Display> = Slot::new("display");
    const AUTHORIZATION: Slot<Self::Authorization> = Slot::new("authorization");
    const EPOCH: Slot<Self::Epoch> = Slot::new("epoch");
    const SERIAL: Slot<Self::Serial> = Slot::new("audio-device");
    const POOL: Slot<Self::Pool> = Slot::new("video-pool");
    const SOURCE: Slot<Self::Source> = Slot::new("native-source");
    const LINK: Slot<Self::Link> = Slot::new("connection");
    const RECORDER: Slot<Self::Recorder> = Slot::new("recorder");
    const PRODUCTION: Slot<Self::Production> = Slot::new("production");
    const SENDER: Slot<Self::Sender> = Slot::new("sender");
    const AUDIO: Slot<Self::Audio> = Slot::new("audio-tap");
    const STREAM: Slot<Self::Stream> = Slot::new("stream");
}
pub(super) struct Native;
impl Bindings for Native {
    type Run = RunDirectory;
    type Journal = JournalWriter;
    type Peer = RemotePeer;
    type ObsSetup = ObsSetup;
    type Display = VaDisplay;
    type Authorization = Authorization;
    type Epoch = AuthorizedEpoch;
    type Serial = AudioDevice;
    type Pool = VideoPool;
    type Source = VideoSource;
    type Link = Link;
    type Recorder = RawRecording;
    type Production = ObsProduction;
    type Sender = ManagedSender;
    type Audio = AudioTap<ManagedSender>;
    type Stream = Stream<ObsProduction>;
}
