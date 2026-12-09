//! Allocation-free reconciliation for a single retained generation.
//!
//! The host prepares a candidate before submitting it. Keep means that no
//! candidate was obtained; Absent means authority or desire was removed.
//! Retirement consumes ownership, including on error: the host must quarantine
//! an uncertified native object rather than free it. This is a commit primitive,
//! not an independent scheduler.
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
    faulted: bool,
}
impl<T> Default for Retained<T> {
    fn default() -> Self { Self { current: None, faulted: false } }
}
impl<T> Retained<T> {
    pub fn current(&self) -> Option<&T> { self.current.as_ref() }
    pub fn faulted(&self) -> bool { self.faulted }
    /// A successful preparation is not authority to release an old resource.
    /// The caller supplies a consuming retirement operation whose failure
    /// transfers any uncertain ownership to its native quarantine.
    pub fn reconcile<E>(&mut self, desired: Replacement<T>, mut retire: impl FnMut(T) -> Result<(), E>)
        -> Result<(), CommitError<E>>
    {
        let candidate = match desired {
            Replacement::Keep if !self.faulted => return Ok(()),
            Replacement::Keep => return Err(CommitError::Faulted(None)),
            Replacement::Absent => None,
            Replacement::Prepared(candidate) => Some(candidate),
        };
        if self.faulted {
            return Err(CommitError::Faulted(candidate.and_then(|c| retire(c).err())));
        }
        if let Some(previous) = self.current.take() {
            if let Err(previous) = retire(previous) {
                self.faulted = true;
                let candidate = candidate.and_then(|c| retire(c).err());
                return Err(CommitError::Retirement { previous, candidate });
            }
        }
        self.current = candidate;
        Ok(())
    }
}
