//! Session close policy. Only the foreground owner can admit a drain.
//! Other participants may revoke sealing or force an abort, never recover it.
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Running,
    Draining,
    Salvaging,
    Aborted,
}

pub struct Closing(Cell<Phase>);

/// Single-use authority. Dropping it without admission defaults to abort.
/// ```compile_fail
/// use splitcast_zero_evidence::DrainPermit;
/// fn twice(permit: DrainPermit) {
///     permit.admit();
///     permit.admit();
/// }
/// ```
pub struct DrainPermit { closing: Rc<Closing> }

impl DrainPermit {
    pub fn admit(self) {
        if self.closing.0.get() == Phase::Running {
            self.closing.0.set(Phase::Draining);
        }
    }
}

impl Closing {
    pub(crate) fn new() -> (Rc<Self>, DrainPermit) {
        let closing = Rc::new(Self(Cell::new(Phase::Running)));
        (closing.clone(), DrainPermit { closing })
    }

    pub fn draining(&self) -> bool {
        matches!(self.0.get(), Phase::Draining | Phase::Salvaging)
    }

    pub fn can_seal(&self) -> bool {
        self.0.get() == Phase::Draining
    }

    pub fn abort(&self) {
        self.0.set(Phase::Aborted);
    }

    /// A recoverable error still allows independent workers to drain.
    pub(crate) fn invalidate(&self) {
        self.0.set(if self.draining() { Phase::Salvaging } else { Phase::Aborted });
    }
}
