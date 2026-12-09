//! Type substitution for testing the exact production declaration.
use super::*;
use splitcast_zero_reactive::{Consume, Ref, Resource, Slot};

/// Backend substitution is an ordinary Rust type contract. It does not
/// introduce a second runtime, scheduler, or declaration language.
pub(in crate::runtime) trait Bindings: Clone + 'static {
    type Journal: Resource<Props = Facts, Inputs = ()>;
    type Peer: Resource<Props = Facts, Inputs = ()>;
    type Display: Resource<Props = Facts, Inputs = Ref<Self::Peer>>;
    type Authorization: Resource<Props = Facts, Inputs = (Ref<Self::Display>, Ref<Self::Journal>)>;
    type Epoch: Resource<Props = Facts, Inputs = Ref<Self::Authorization>>;
    type Serial: Resource<Props = Facts, Inputs = (Ref<Self::Authorization>, Ref<Self::Epoch>)>;
    type Source: Resource<Props = Facts, Inputs = (Ref<Self::Display>, Ref<Self::Epoch>, Ref<Self::Serial>)>;
    type Link: Resource<Props = Facts, Inputs = (Ref<Self::Source>, Ref<Self::Peer>, Ref<Self::Journal>)>;
    type Recorder: Resource<Props = Facts, Inputs = Ref<Self::Peer>>;
    type Production: Resource<Props = Facts, Inputs = Ref<Self::Peer>>;
    type Sender: Resource<Props = Facts, Inputs = (Ref<Self::Source>, Consume<Self::Link>, Ref<Self::Journal>,
        Ref<Self::Epoch>, Option<Ref<Self::Recorder>>, Option<Ref<Self::Production>>)>;
    type Audio: Resource<Props = Facts, Inputs = (Ref<Self::Sender>, Ref<Self::Serial>)>;

    // Stable names shared by the declaration and the native runner.
    const JOURNAL: Slot<Self::Journal> = Slot::new("journal");
    const PEER: Slot<Self::Peer> = Slot::new("peer");
    const DISPLAY: Slot<Self::Display> = Slot::new("display");
    const AUTHORIZATION: Slot<Self::Authorization> = Slot::new("authorization");
    const EPOCH: Slot<Self::Epoch> = Slot::new("epoch");
    const SERIAL: Slot<Self::Serial> = Slot::new("audio-device");
    const SOURCE: Slot<Self::Source> = Slot::new("native-source");
    const LINK: Slot<Self::Link> = Slot::new("connection");
    const RECORDER: Slot<Self::Recorder> = Slot::new("recorder");
    const PRODUCTION: Slot<Self::Production> = Slot::new("production");
    const SENDER: Slot<Self::Sender> = Slot::new("sender");
    const AUDIO: Slot<Self::Audio> = Slot::new("audio-tap");
}
#[derive(Clone)]
pub(in crate::runtime) struct Native;
impl Bindings for Native {
    type Journal = JournalHost;
    type Peer = Peer;
    type Display = DisplayHost;
    type Authorization = CaptureHost;
    type Epoch = EpochHost;
    type Serial = AudioSerial;
    type Source = SourceHost;
    type Link = Link;
    type Recorder = RecorderHost;
    type Production = ProductionHost;
    type Sender = SenderHost;
    type Audio = AudioHost;
}
