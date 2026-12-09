//! Allocation-free reconciliation for a single retained generation.
//!
//! The host prepares a candidate before submitting it. Keep means that no
//! candidate was obtained; Absent means authority or desire was removed.
//! Retirement consumes ownership, including on error: the host must quarantine
//! an uncertified native object rather than free it. This is a commit primitive,
//! not an independent scheduler.
use crate::model::{Evidence, Effect, Intent, Phase};

#[derive(Debug)]
pub enum Replacement<T> {
    Keep,
    Absent,
    Prepared(T),
}
#[derive(Debug, PartialEq, Eq)]
pub enum CommitError<E> {
    Faulted(Option<E>),
    Retirement { previous: E, candidate: Option<E> },
}
#[derive(Debug)]
pub struct Retained<T> {
    current: Option<T>,
    phase: Phase,
}
impl<T> Default for Retained<T> {
    fn default() -> Self { Self { current: None, phase: Phase::Vacant } }
}
impl<T> Retained<T> {
    pub fn current(&self) -> Option<&T> { if self.phase.published() { self.current.as_ref() } else { None } }
    pub fn faulted(&self) -> bool { self.phase == Phase::Uncertain }
    /// A successful preparation is not authority to release an old resource.
    /// The caller supplies a consuming retirement operation whose failure
    /// transfers any uncertain ownership to its native quarantine.
    pub fn reconcile<E>(&mut self, desired: Replacement<T>, mut retire: impl FnMut(T) -> Result<(), E>)
        -> Result<(), CommitError<E>>
    {
        let (intent, candidate) = match desired {
            Replacement::Keep if !self.faulted() => return Ok(()),
            Replacement::Keep => return Err(CommitError::Faulted(None)),
            Replacement::Absent => (Intent::Absent, None),
            Replacement::Prepared(candidate) => (Intent::Replace, Some(candidate)),
        };
        if self.faulted() {
            return Err(CommitError::Faulted(candidate.and_then(|c| retire(c).err())));
        }
        // The caller already prepared the next native generation. The same
        // retirement gate as the graph must certify release before publish.
        if self.phase.select(intent, true, true) == Effect::Retire {
            self.phase.begin_retire();
            let previous = self.current.take().expect("published retained owner");
            if let Err(previous) = retire(previous) {
                self.phase.retired(Evidence::Unknown);
                let candidate = candidate.and_then(|c| retire(c).err());
                return Err(CommitError::Retirement { previous, candidate });
            }
            self.phase.retired(Evidence::Complete);
        }
        if let Some(candidate) = candidate {
            debug_assert_eq!(self.phase.select(Intent::Keep, true, true), Effect::Acquire);
            self.phase = Phase::acquired();
            // Prepared is native evidence of successful readiness, not of
            // previous retirement. Both proofs precede publication.
            self.phase.ready(Evidence::Complete);
            self.current = Some(candidate);
        }

        Ok(())
    }
}
