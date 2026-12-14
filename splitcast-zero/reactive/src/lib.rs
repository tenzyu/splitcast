//! Domain-independent Declarative Resource Reconciliation.
//! Public contracts only; execution and declaration mechanics are internal.
#![forbid(unsafe_code)]

mod app;
mod driver;
pub use driver::{Outcome, Progress};
mod desired;
mod graph;
mod reconcile;
mod resource;
mod retained;
mod model;

pub use app::{App, Component, Scope, State};
pub use desired::{Desired, Slot, Node, ResolveInputs, Consumed, Identified};
pub use reconcile::{Runtime, Status, Event, Stamp};
pub use model::{Handover, Operation, OperationKind, Completion};
pub use resource::{Access, AffineResource, Update, Watch, Consume, Dependency, ExclusiveKey, Health, Identity,
    Inputs, Key, Readiness, Ref, Resource, Retirement, Task, Transfer};

pub use retained::{CommitError, Replacement, Retained};

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error { message: String, rejected: bool }
impl Error {
    pub fn new(message: impl Into<String>) -> Self { Self { message: message.into(), rejected: false } }
    /// Acquisition rejected before any unowned native effect, or after certified cleanup.
    pub fn rejected(message: impl Into<String>) -> Self { Self { message: message.into(), rejected: true } }
    pub(crate) fn clean_rejection(&self) -> bool { self.rejected }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(&self.message) }
}
impl std::error::Error for Error {}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self { Self::new(e.to_string()) }
}
pub type Result<T> = std::result::Result<T, Error>;
