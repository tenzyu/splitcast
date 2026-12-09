//! Domain-independent Declarative Resource Reconciliation.
//! Public contracts only; execution and declaration mechanics are internal.
#![forbid(unsafe_code)]

mod app;
mod desired;
mod graph;
mod reconcile;
mod resource;
mod retained;
mod model;

pub use app::{App, Component, Scope, State};
pub use desired::{Desired, Slot, Node, ResolveInputs, Consumed, Identified};
pub use reconcile::{Runtime, Status, Event, Stamp};
pub use resource::{Access, AffineResource, Change, Consume, Dependency, Health, Identity,
    Inputs, Key, Readiness, Ref, Resource, Retirement, Task, Transfer};

pub use retained::{CommitError, Replacement, Retained};

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(String);
impl Error {
    pub fn new(message: impl Into<String>) -> Self { Self(message.into()) }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(&self.0) }
}
impl std::error::Error for Error {}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self { Self::new(e.to_string()) }
}
pub type Result<T> = std::result::Result<T, Error>;
