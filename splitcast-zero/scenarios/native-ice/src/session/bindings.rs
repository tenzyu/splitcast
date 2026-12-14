//! Compile-time substitution for testing the actual desired graph.
use splitcast_zero_evidence::{Report, RunDirectory};
use splitcast_zero_capture_control::{Authorization, AuthorizedEpoch};
use splitcast_zero_audio::{AudioTap, AudioDevice};
use splitcast_zero_transport::components::{RawRecording, RemotePeer};
use splitcast_zero_obs_production::{ObsProduction, ObsSetup, ProductionBackend};
use splitcast_zero_flestr::components::{JournalWriter, ManagedSender, Stream, Link, VaDisplay, VideoPool, VideoSource, PipelineHosts};
use splitcast_zero_reactive::{Ref, Resource};

pub(super) trait Bindings: PipelineHosts<
    ObsSetup: Resource<Props = (ProductionBackend, u64), Inputs = Ref<Self::Peer>>,
    Production: Resource<Props = (u64, Report), Inputs = (Ref<Self::Peer>, Ref<Self::Run>, Ref<Self::ObsSetup>)>,
> {}
impl<T> Bindings for T where T: PipelineHosts<
    ObsSetup: Resource<Props = (ProductionBackend, u64), Inputs = Ref<T::Peer>>,
    Production: Resource<Props = (u64, Report), Inputs = (Ref<T::Peer>, Ref<T::Run>, Ref<T::ObsSetup>)>,
> {}
pub(super) struct Native;
impl PipelineHosts for Native {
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
