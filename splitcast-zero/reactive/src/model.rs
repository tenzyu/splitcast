//! Generational transition algebra. Native completion is evidence, not intent.
use crate::Result;

/// Physical overlap is opt-in. The default never acquires a second owner
/// before the first has supplied a retirement certificate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Handover {
    #[default]
    Exclusive,
    /// Preparing a candidate is safe while the old owner exists. Publishing
    /// the candidate still requires certified release of the old owner.
    Retained,
    /// Both physical generations are independent (including failure).
    /// A prepared candidate can publish while old readers drain.
    Parallel,
}
impl Handover {
    pub(crate) const fn can_prepare(self, predecessor: bool) -> bool {
        !predecessor || !matches!(self, Self::Exclusive)
    }
    pub(crate) const fn can_publish(self, predecessor: bool) -> bool {
        !predecessor || matches!(self, Self::Parallel)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    Vacant,
    Preparing,
    Prepared,
    Published,
    Revoked,
    Retiring,
    ObservationFailed,
    Uncertain,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Intent { Absent, Keep, Update, Replace }
impl Intent {
    pub(super) const fn removes(self) -> bool { matches!(self, Self::Absent | Self::Replace) }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Evidence { Complete, Pending, Unknown }

impl Phase {
    pub(super) const fn published(self) -> bool { matches!(self, Self::Published) }
    pub(super) const fn retiring(self) -> bool {
        matches!(self, Self::Revoked | Self::Retiring | Self::ObservationFailed | Self::Uncertain | Self::Vacant)
    }
    pub(super) const fn acquired() -> Self { Self::Preparing }
    pub(super) fn ready(&mut self, evidence: Evidence) {
        // Cancellation cannot resurrect a revoked preparing generation.
        assert!(matches!(*self, Self::Preparing | Self::Revoked));
        match evidence {
            Evidence::Complete if *self == Self::Preparing => *self = Self::Prepared,
            Evidence::Unknown => *self = Self::Uncertain,
            _ => {}
        }
    }
    pub(super) fn publish(&mut self, policy: Handover, predecessor: bool) -> bool {
        if *self != Self::Prepared || !policy.can_publish(predecessor) { return false; }
        *self = Self::Published;
        true
    }
    pub(super) fn revoke(&mut self) {
        if matches!(*self, Self::Preparing | Self::Prepared | Self::Published) {
            *self = Self::Revoked;
        }
    }
    pub(super) fn begin_retire(&mut self) {
        assert_ne!(*self, Self::Vacant);
        *self = Self::Retiring;
    }
    pub(super) fn retired(&mut self, evidence: Evidence) {
        assert_eq!(*self, Self::Retiring);
        *self = match evidence {
            Evidence::Complete => Self::Vacant,
            Evidence::Pending => Self::Retiring,
            Evidence::Unknown => Self::Uncertain,
        };
    }
}

/// Native operation identity. The runtime issues it; hosts can copy it to
/// their actual completion source. A ticket alone is not completion evidence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Operation {
    pub(crate) app: u64,
    pub(crate) generation: u64,
    pub(crate) serial: u64,
    pub(crate) kind: OperationKind,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperationKind { Readiness, Retirement }
impl Operation {
    pub fn generation(self) -> u64 { self.generation }
    pub fn kind(self) -> OperationKind { self.kind }
    /// The trusted native host attests completion of this exact operation.
    /// For Retirement, success certifies that dropping the owner is safe.
    /// Merely requesting cancellation is not a valid success.
    pub fn complete(self, evidence: Result<()>) -> Completion {
        Completion { operation: self, evidence }
    }
}
#[derive(Debug)]
pub struct Completion {
    pub(crate) operation: Operation,
    pub(crate) evidence: Result<()>,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preparation_publication_and_release_have_separate_guards() {
        for mode in [Handover::Exclusive, Handover::Retained, Handover::Parallel] {
            for predecessor in [false, true] {
                assert_eq!(mode.can_prepare(predecessor), !predecessor || mode != Handover::Exclusive);
                let mut phase = Phase::acquired();
                assert!(!phase.publish(mode, predecessor));
                phase.ready(Evidence::Pending);
                assert_eq!(phase, Phase::Preparing);
                phase.ready(Evidence::Complete);
                assert_eq!(phase, Phase::Prepared);
                let permitted = !predecessor || mode == Handover::Parallel;
                assert_eq!(phase.publish(mode, predecessor), permitted);
                assert_eq!(phase.published(), permitted);
                phase.revoke();
                assert!(!phase.publish(mode, false));
                phase.begin_retire();
                phase.retired(Evidence::Unknown);
                assert_eq!(phase, Phase::Uncertain);
                phase.begin_retire();
                phase.retired(Evidence::Complete);
                assert_eq!(phase, Phase::Vacant);
            }
        }
    }
    #[test]
    fn cancelled_readiness_never_publishes() {
        let mut phase = Phase::acquired();
        phase.revoke();
        phase.ready(Evidence::Complete);
        assert_eq!(phase, Phase::Revoked);
        assert!(!phase.publish(Handover::Parallel, false));
    }
}
