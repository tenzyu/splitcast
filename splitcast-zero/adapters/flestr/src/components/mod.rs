//! Declarative resource owners for the Flestr adapter. No application entry
//! point, OBS dependency or alternative reconciliation engine.
mod evidence;
mod journal;
mod link;
mod sender;
mod stream;
mod video;
pub use evidence::{JournalSpec, JournalWriter};
pub use link::{LinkSpec, Link};
pub use sender::{SenderSpec, ManagedSender, Pcm};
pub use stream::{Stream, StreamSpec};
pub use video::{SourceInputs, VaDisplay, VideoPool, VideoSource};
pub const RATE: u64 = 12_000_000;

mod pipeline;
pub use pipeline::{AuditedPipeline, PipelineHosts, PipelineSpec, DrivePorts, SenderPorts, SenderInputs, StreamInputs};
