//! Pure resource transition relation.
//!
//! The graph and retained slot are interpreters of these rules. Physical
//! ownership is separate from publication: Preparing and Retiring own a
//! generation that callers may not use. Uncertain retirement keeps the
//! dependency closure protected. No rule infers completion from absence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    Vacant,
    Preparing,
    Published,
    Retiring,
    Uncertain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Intent {
    Absent,
    Keep,
    Update,
    Replace,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Effect {
    Idle,
    Blocked,
    Acquire,
    AwaitReady,
    Update,
    Retire,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Evidence {
    Complete,
    Pending,
    Unknown,
}

impl Intent {
    pub(super) const fn removes(self) -> bool {
        matches!(self, Self::Absent | Self::Replace)
    }
}

impl Phase {
    pub(super) const fn published(self) -> bool {
        matches!(self, Self::Published)
    }

    pub(super) const fn retiring(self) -> bool {
        matches!(self, Self::Retiring | Self::Uncertain)
    }

    /// Select one enabled effect. Readiness and release proofs are different
    /// guards. Blocked does not authorize an effect or imply terminal failure.
    pub(super) const fn select(self, intent: Intent, ready: bool, released: bool) -> Effect {
        use Effect::*;
        use Phase::*;
        if matches!(self, Vacant) {
            return if matches!(intent, Intent::Absent) { Idle }
                else if ready { Acquire } else { Blocked };
        }
        if self.retiring() || intent.removes()
            || matches!((self, intent), (Preparing, Intent::Update))
        {
            return if released { Retire } else { Blocked };
        }
        match self {
            Preparing => if ready { AwaitReady } else { Blocked },
            Published => match intent {
                Intent::Update if ready => Update,
                Intent::Update => Blocked,
                _ => Idle,
            },
            _ => unreachable!(),
        }
    }

    /// A native owner has already returned successfully from acquisition.
    pub(super) const fn acquired() -> Self {
        Self::Preparing
    }

    /// Only readiness evidence can publish a generation.
    pub(super) fn ready(&mut self, evidence: Evidence) {
        assert_eq!(*self, Self::Preparing);
        if evidence == Evidence::Complete {
            *self = Self::Published;
        }
    }

    /// Retirement is irreversible even if desired state changes back.
    pub(super) fn begin_retire(&mut self) {
        assert_ne!(*self, Self::Vacant);
        *self = Self::Retiring;
    }

    /// Only certified retirement can erase the owner's physical presence.
    /// Unknown is distinct from Pending; a recovery caller may explicitly
    /// request another proof under the native host's repeatable contract.
    pub(super) fn retired(&mut self, evidence: Evidence) {
        assert_eq!(*self, Self::Retiring);
        *self = match evidence {
            Evidence::Complete => Self::Vacant,
            Evidence::Pending => Self::Retiring,
            Evidence::Unknown => Self::Uncertain,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Independent reference interpreter: a record of facts rather than the
    // enum used in production. Enumerate actions, guards and observations.
    // This checks local safety, not unbounded native liveness.
    #[derive(Clone, Copy, Debug)]
    struct Facts { owns: bool, published: bool, stopping: bool, unknown: bool }

    fn reference(f: Facts, intent: Intent, ready: bool, released: bool) -> Effect {
        if !f.owns {
            if intent == Intent::Absent { return Effect::Idle; }
            return if ready { Effect::Acquire } else { Effect::Blocked };
        }
        let wants_removal = intent == Intent::Absent || intent == Intent::Replace
            || (!f.published && intent == Intent::Update);
        if f.stopping || f.unknown || wants_removal {
            return if released { Effect::Retire } else { Effect::Blocked };
        }
        if !f.published {
            return if ready { Effect::AwaitReady } else { Effect::Blocked };
        }
        if intent == Intent::Update {
            return if ready { Effect::Update } else { Effect::Blocked };
        }
        Effect::Idle
    }

    #[test]
    fn exhaustive_decision_table_matches_fact_interpreter() {
        let cases = [
            (Phase::Vacant, Facts { owns:false, published:false, stopping:false, unknown:false }),
            (Phase::Preparing, Facts { owns:true, published:false, stopping:false, unknown:false }),
            (Phase::Published, Facts { owns:true, published:true, stopping:false, unknown:false }),
            (Phase::Retiring, Facts { owns:true, published:false, stopping:true, unknown:false }),
            (Phase::Uncertain, Facts { owns:true, published:false, stopping:true, unknown:true }),
        ];
        for (phase, facts) in cases {
            for intent in [Intent::Absent, Intent::Keep, Intent::Update, Intent::Replace] {
                for ready in [false, true] {
                    for released in [false, true] {
                        let actual = phase.select(intent, ready, released);
                        assert_eq!(actual, reference(facts, intent, ready, released));
                        if actual == Effect::Acquire { assert!(!facts.owns && ready); }
                        if actual == Effect::Retire { assert!(facts.owns && released); }
                    }
                }
            }
        }
    }

    #[test]
    fn retirement_cannot_resurrect_and_unknown_is_not_completion() {
        for initial in [Phase::Preparing, Phase::Published, Phase::Retiring, Phase::Uncertain] {
            for evidence in [Evidence::Pending, Evidence::Unknown, Evidence::Complete] {
                let mut phase = initial;
                phase.begin_retire();
                phase.retired(evidence);
                assert!(!phase.published());
                assert_eq!(phase == Phase::Vacant, evidence == Evidence::Complete);
                if evidence != Evidence::Complete {
                    assert_eq!(phase.select(Intent::Keep, true, false), Effect::Blocked);
                    assert_eq!(phase.select(Intent::Keep, true, true), Effect::Retire);
                }
            }
        }
    }
}
