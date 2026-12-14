//! Behavioral tests of the actual reconciler, not a separate lifecycle engine.
use splitcast_zero_reactive::*;
use std::cell::{Cell, RefCell};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Spec(u32, Handover);
thread_local! {
    static READY: Cell<Option<u32>> = const { Cell::new(None) };
    static RETIRE: Cell<Option<u32>> = const { Cell::new(None) };
    static REJECT: Cell<Option<u32>> = const { Cell::new(None) };
    static RETIRE_FAIL: Cell<Option<u32>> = const { Cell::new(None) };
    static READ_FAIL: Cell<Option<u32>> = const { Cell::new(None) };
    static READER_WAIT: Cell<bool> = const { Cell::new(false) };
    static TICKETS: RefCell<Vec<Operation>> = const { RefCell::new(vec![]) };
    static TRACE: RefCell<Vec<(char,u32)>> = const { RefCell::new(vec![]) };
}
fn note(op: char, value: u32) {
    TRACE.with(|t| t.borrow_mut().push((op, value)));
}
fn trace() -> Vec<(char, u32)> {
    TRACE.with(|t| std::mem::take(&mut *t.borrow_mut()))
}
fn ticket() -> Operation {
    TICKETS.with(|t| t.borrow_mut().remove(0))
}

struct Native(u32);
impl Resource for Native {
    type Props = Spec;
    type Inputs = ();
    fn mount(p: &Spec, _: &(), _: &Access<'_>) -> Result<Self> {
        if REJECT.with(Cell::get) == Some(p.0) {
            return Err(Error::rejected("clean rejection"));
        }
        note('+', p.0);
        Ok(Self(p.0))
    }
    fn handover(_: &Spec, new: &Spec) -> Handover {
        new.1
    }
    fn ready(&mut self, _: &Spec, _: &(), a: &Access<'_>) -> Result<Readiness> {
        if READY.with(Cell::get) == Some(self.0) {
            TICKETS.with(|t| t.borrow_mut().push(a.operation().unwrap()));
            Ok(Readiness::Awaiting)
        } else {
            Ok(Readiness::Ready)
        }
    }
    fn observe(&self, _: &Spec, _: &(), _: &Access<'_>) -> Result<Health> {
        if READ_FAIL.with(Cell::get) == Some(self.0) {
            return Err(Error::new("native owner lost"));
        }
        Ok(Health::Current)
    }
    fn retire(&mut self, _: &Spec, _: &(), a: &Access<'_>) -> Result<Retirement> {
        if RETIRE_FAIL.with(Cell::get) == Some(self.0) {
            return Err(Error::new("uncertified release"));
        }
        if RETIRE.with(Cell::get) == Some(self.0) {
            TICKETS.with(|t| t.borrow_mut().push(a.operation().unwrap()));
            Ok(Retirement::Awaiting)
        } else {
            note('-', self.0);
            Ok(Retirement::Ready)
        }
    }
}
impl Task for Native {
    type Output = u32;
    fn run(&mut self, _: &Spec, _: &(), _: &Access<'_>) -> Result<u32> {
        Ok(self.0)
    }
}
struct Reader(u32);
impl Resource for Reader {
    type Props = ();
    type Inputs = Ref<Native>;
    fn mount(_: &(), input: &Self::Inputs, a: &Access<'_>) -> Result<Self> {
        let value = a.get(input)?.0;
        note('r', value);
        Ok(Self(value))
    }
    fn retire(&mut self, _: &(), input: &Self::Inputs, a: &Access<'_>) -> Result<Retirement> {
        // A reader retiring after a publication switch must access its old
        // exact generation, even when that generation is no longer published.
        assert_eq!(a.get(input)?.0, self.0);
        if READER_WAIT.with(Cell::get) {
            return Ok(Retirement::Pending);
        }
        note('d', self.0);
        Ok(Retirement::Ready)
    }
}

#[test]
fn mount_failure_does_not_poison_independent_tasks_or_retry() -> Result<()> {
    REJECT.with(|f| f.set(Some(1)));
    let added = State::new(false);
    let mut app = App::new(|s| {
        let bad = s.resource::<Native>("a", Spec(1, Handover::Exclusive), ())?;
        s.resource::<Reader>("child", (), bad.clone())?;
        let good = s.resource::<Native>("z", Spec(9, Handover::Exclusive), ())?;
        if s.read(&added) {
            s.resource::<Native>("later", Spec(10, Handover::Exclusive), ())?;
        }
        Ok((bad, good))
    });
    assert!(
        app.flush()
            .unwrap_err()
            .to_string()
            .contains("clean rejection")
    );
    assert_eq!(trace(), [('+', 9)]);
    let (bad, good) = app.output().unwrap().clone();
    assert!(app.runtime().fault_at(&bad).is_some());
    assert!(app.runtime().fault_at(&good).is_none());
    assert_eq!(app.run_task(&good)?, 9);
    REJECT.with(|f| f.set(None));
    assert!(app.set(&added, true).is_err());
    assert_eq!(
        trace(),
        [('+', 10)],
        "unchanged failed acquisition was not retried"
    );
    app.shutdown()?;
    assert!(app.runtime().retirement_certified());
    Ok(())
}

#[test]
fn parallel_handover_routes_old_retirement_and_keeps_reader_binding() -> Result<()> {
    let desired = State::new(1);
    let mut app = App::new(|s| {
        let value = s.read(&desired);
        let p = s.resource::<Native>("producer", Spec(value, Handover::Parallel), ())?;
        let r = s.resource::<Reader>("reader", (), p.clone())?;
        Ok((p, r))
    });
    app.flush()?;
    let (producer, reader) = app.output().unwrap().clone();
    let old = app.runtime().stamp(&producer)?;
    trace();
    READY.with(|f| f.set(Some(2)));
    assert!(matches!(app.set(&desired, 2)?, Status::Pending(_)));
    let ready = ticket();
    assert_eq!(ready.kind(), OperationKind::Readiness);
    assert_eq!(app.get(&producer)?.0, 1);
    assert_eq!(app.get(&reader)?.0, 1);
    assert_eq!(trace(), [('+', 2)]);
    assert!(matches!(app.flush()?, Status::Pending(_)));
    assert!(
        TICKETS.with(|t| t.borrow().is_empty()),
        "external op must not be issued twice"
    );
    READER_WAIT.with(|f| f.set(true));
    assert!(app.complete(ready.complete(Ok(())))?);
    assert!(!app.complete(ready.complete(Ok(())))?);
    assert!(matches!(app.flush()?, Status::Pending(_)));
    let current = app.runtime().stamp(&producer)?;
    assert_ne!(old.generation(), current.generation());
    assert_eq!(app.get(&producer)?.0, 2);
    assert!(app.get(&reader).is_err());
    assert_eq!(app.runtime().mounted_len(), 3);
    RETIRE.with(|f| f.set(Some(1)));
    READER_WAIT.with(|f| f.set(false));
    assert!(matches!(app.flush()?, Status::Pending(_)));
    let release = ticket();
    assert_eq!(release.generation(), old.generation());
    assert_eq!(release.kind(), OperationKind::Retirement);
    assert_eq!(app.get(&reader)?.0, 2);
    assert!(trace().contains(&('d', 1)));
    assert!(app.complete(release.complete(Ok(())))?);
    assert!(!app.complete(release.complete(Ok(())))?);
    assert_eq!(app.flush()?, Status::Stable);
    assert_eq!(app.runtime().mounted_len(), 2);
    assert!(app.runtime().is_current(&current));
    app.shutdown()?;
    Ok(())
}

#[test]
fn retained_candidate_waits_for_exact_predecessor_release() -> Result<()> {
    let desired = State::new(1);
    let mut app = App::new(|s| {
        let value = s.read(&desired);
        s.resource::<Native>("native", Spec(value, Handover::Retained), ())
    });
    app.flush()?;
    let reference = app.output().unwrap().clone();
    let old = app.runtime().stamp(&reference)?;
    RETIRE.with(|f| f.set(Some(1)));
    trace();
    assert!(matches!(app.set(&desired, 2)?, Status::Pending(_)));
    let release = ticket();
    assert_eq!(release.generation(), old.generation());
    assert_eq!(app.runtime().mounted_len(), 2);
    assert!(app.get(&reference).is_err());
    assert_eq!(trace(), [('+', 2)]);
    assert!(app.complete(release.complete(Ok(())))?);
    assert_eq!(app.flush()?, Status::Stable);
    assert_eq!(app.get(&reference)?.0, 2);
    app.shutdown()?;
    Ok(())
}

#[test]
fn retained_release_failure_never_publishes_candidate() -> Result<()> {
    let desired = State::new(1);
    let mut app = App::new(|s| {
        let value = s.read(&desired);
        s.resource::<Native>("native", Spec(value, Handover::Retained), ())
    });
    app.flush()?;
    let reference = app.output().unwrap().clone();
    RETIRE_FAIL.with(|f| f.set(Some(1)));
    assert!(app.set(&desired, 2).is_err());
    assert!(app.get(&reference).is_err());
    assert!(app.flush().is_err());
    assert!(app.get(&reference).is_err());
    RETIRE_FAIL.with(|f| f.set(None));
    app.shutdown()?;
    assert!(app.runtime().retirement_certified());
    Ok(())
}

#[test]
fn clean_candidate_rejection_preserves_old_publication() -> Result<()> {
    let desired = State::new(1);
    let mut app = App::new(|s| {
        let value = s.read(&desired);
        s.resource::<Native>("native", Spec(value, Handover::Retained), ())
    });
    app.flush()?;
    let reference = app.output().unwrap().clone();
    let old = app.runtime().stamp(&reference)?;
    REJECT.with(|f| f.set(Some(2)));
    assert!(app.set(&desired, 2).is_err());
    assert!(app.runtime().is_current(&old));
    assert_eq!(app.get(&reference)?.0, 1);
    app.shutdown()?;
    Ok(())
}

#[test]
fn cancelled_readiness_requires_evidence_and_never_resurrects() -> Result<()> {
    let desired = State::new(true);
    READY.with(|f| f.set(Some(1)));
    let mut app = App::new(|s| {
        if s.read(&desired) {
            Ok(Some(s.resource::<Native>(
                "native",
                Spec(1, Handover::Exclusive),
                (),
            )?))
        } else {
            Ok(None)
        }
    });
    assert!(matches!(app.flush()?, Status::Pending(_)));
    let op = ticket();
    let reference = app.output().unwrap().clone().unwrap();
    assert!(matches!(app.set(&desired, false)?, Status::Pending(_)));
    assert_eq!(trace(), [('+', 1)]);
    assert!(app.complete(op.complete(Ok(())))?);
    assert!(app.get(&reference).is_err());
    assert_eq!(app.flush()?, Status::Stable);
    assert_eq!(trace(), [('-', 1)]);
    assert!(!app.complete(op.complete(Ok(())))?);
    app.shutdown()?;
    Ok(())
}

#[test]
fn foreign_ticket_and_cancelled_candidate_cannot_commit() -> Result<()> {
    READY.with(|f| f.set(Some(2)));
    let desired = State::new(1);
    let mut app = App::new(|s| {
        let value = s.read(&desired);
        s.resource::<Native>("native", Spec(value, Handover::Parallel), ())
    });
    app.flush()?;
    app.set(&desired, 2)?;
    let op = ticket();
    let mut other = App::new(|s| s.resource::<Native>("native", Spec(2, Handover::Parallel), ()));
    other.flush()?;
    let other_op = ticket();
    assert!(!other.complete(op.complete(Ok(())))?);
    assert!(!app.complete(other_op.complete(Ok(())))?);
    app.set(&desired, 1)?;
    assert!(app.complete(op.complete(Ok(())))?);
    app.flush()?;
    assert_eq!(app.get(app.output().unwrap())?.0, 1);
    assert!(other.complete(other_op.complete(Ok(())))?);
    other.flush()?;
    other.shutdown()?;
    app.shutdown()?;
    Ok(())
}

struct UnknownMount;
impl Resource for UnknownMount {
    type Props = ();
    type Inputs = Ref<Native>;
    fn mount(_: &(), p: &Self::Inputs, a: &Access<'_>) -> Result<Self> {
        a.get(p)?;
        Err(Error::new("effect acknowledgment lost"))
    }
    fn retire(&mut self, _: &(), _: &Self::Inputs, _: &Access<'_>) -> Result<Retirement> {
        unreachable!("no owner returned from mount")
    }
}
#[test]
fn unknown_mount_preserves_dependency_but_not_unrelated_owner() -> Result<()> {
    let mut app = App::new(|s| {
        let p = s.resource::<Native>("parent", Spec(1, Handover::Exclusive), ())?;
        s.resource::<UnknownMount>("unknown", (), p.clone())?;
        let z = s.resource::<Native>("z", Spec(9, Handover::Exclusive), ())?;
        Ok((p, z))
    });
    assert!(app.flush().is_err());
    assert_eq!(app.get(&app.output().unwrap().1)?.0, 9);
    assert!(app.shutdown().is_err());
    assert_eq!(app.runtime().mounted_len(), 1);
    assert!(!app.runtime().retirement_certified());
    let events = trace();
    assert!(events.contains(&('-', 9)));
    assert!(!events.contains(&('-', 1)));
    Ok(())
}

#[test]
fn observation_fault_invalidates_consumers_but_allows_independent_replacement() -> Result<()> {
    let desired = State::new(9);
    let mut app = App::new(|s| {
        let p = s.resource::<Native>("a", Spec(1, Handover::Exclusive), ())?;
        let r = s.resource::<Reader>("reader", (), p.clone())?;
        let value = s.read(&desired);
        let z = s.resource::<Native>("z", Spec(value, Handover::Exclusive), ())?;
        Ok((p, r, z))
    });
    app.flush()?;
    let (p, r, z) = app.output().unwrap().clone();
    trace();
    READ_FAIL.with(|f| f.set(Some(1)));
    assert!(app.poll().is_err());
    assert!(app.get(&p).is_err());
    assert!(app.get(&r).is_err());
    assert_eq!(app.get(&z)?.0, 9);
    assert!(app.set(&desired, 10).is_err());
    assert_eq!(app.get(&z)?.0, 10);
    app.shutdown()?;
    Ok(())
}

#[test]
fn unknown_overlapping_preparation_does_not_release_predecessor() -> Result<()> {
    let desired = State::new(1);
    let mut app = App::new(|s| {
        let v = s.read(&desired);
        s.resource::<Native>("native", Spec(v, Handover::Retained), ())
    });
    app.flush()?;
    let reference = app.output().unwrap().clone();
    trace();
    READY.with(|f| f.set(Some(2)));
    app.set(&desired, 2)?;
    let op = ticket();
    assert!(app.complete(op.complete(Err(Error::new("unknown readiness"))))?);
    assert!(app.flush().is_err());
    assert!(app.get(&reference).is_err());
    RETIRE_FAIL.with(|f| f.set(Some(2)));
    assert!(app.shutdown().is_err());
    assert!(!app.runtime().retirement_certified());
    assert!(!trace().contains(&('-', 1)));
    RETIRE_FAIL.with(|f| f.set(None));
    app.shutdown()?;
    assert!(app.runtime().retirement_certified());
    assert_eq!(trace(), [('-', 2), ('-', 1)]);
    Ok(())
}

struct Claimed;
impl Resource for Claimed {
    type Props = u32;
    type Inputs = ();
    fn exclusive(_: &u32) -> Option<ExclusiveKey> {
        Some(ExclusiveKey::of::<Self>(7))
    }
    fn mount(p: &u32, _: &(), _: &Access<'_>) -> Result<Self> {
        note('+', *p);
        Ok(Self)
    }
    fn retire(&mut self, p: &u32, _: &(), a: &Access<'_>) -> Result<Retirement> {
        if RETIRE.with(Cell::get) == Some(*p) {
            TICKETS.with(|t| t.borrow_mut().push(a.operation().unwrap()));
            Ok(Retirement::Awaiting)
        } else {
            note('-', *p);
            Ok(Retirement::Ready)
        }
    }
}

#[test]
fn exclusive_claim_is_held_across_logical_keys_until_completion() -> Result<()> {
    let desired = State::new(1);
    let mut app = App::new(|s| {
        let v = s.read(&desired);
        let key = if v == 1 { "a" } else { "b" };
        s.resource::<Claimed>(key, v, ())
    });
    app.flush()?;
    trace();
    RETIRE.with(|f| f.set(Some(1)));
    assert!(matches!(app.set(&desired, 2)?, Status::Pending(_)));
    assert!(trace().is_empty());
    assert_eq!(app.runtime().mounted_len(), 1);
    let op = ticket();
    assert!(app.complete(op.complete(Ok(())))?);
    assert_eq!(app.flush()?, Status::Stable);
    assert_eq!(trace(), [('+', 2)]);
    app.shutdown()?;
    Ok(())
}

#[test]
fn duplicate_exclusive_claim_is_rejected_before_native_effect() {
    let mut app = App::new(|s| {
        s.resource::<Claimed>("a", 1, ())?;
        s.resource::<Claimed>("b", 2, ())
    });
    assert!(app.flush().is_err());
    assert!(trace().is_empty());
    assert_eq!(app.runtime().mounted_len(), 0);
}

#[test]
fn historical_parallel_retirement_failure_does_not_block_new_consumers() -> Result<()> {
    let desired = State::new(1u32);
    let add = State::new(false);
    let mut app = App::new(|s| {
        let value = s.read(&desired);
        let p = s.resource::<Native>("producer", Spec(value, Handover::Parallel), ())?;
        let r = if s.read(&add) {
            Some(s.resource::<Reader>("new-reader", (), p.clone())?)
        } else {
            None
        };
        Ok((p, r))
    });
    app.flush()?;
    let p = app.output().unwrap().0.clone();
    let old = app.runtime().stamp(&p)?;
    RETIRE_FAIL.with(|x| x.set(Some(1)));
    assert!(app.set(&desired, 2).is_err());
    assert_eq!(app.get(&p)?.0, 2);
    // The old owner is still quarantined; unrelated new reads of the
    // independently published owner must not inherit the old fault.
    assert!(app.set(&add, true).is_err());
    let r = app.output().unwrap().1.as_ref().unwrap();
    assert_eq!(app.get(r)?.0, 2);
    assert!(app.runtime().fault_at(&p).is_none());
    assert!(app.runtime().fault_generation(&old).is_some());
    assert_eq!(app.runtime().mounted_len(), 3);
    RETIRE_FAIL.with(|x| x.set(None));
    app.shutdown()?;
    Ok(())
}

struct Grandchild;
impl Resource for Grandchild {
    type Props = ();
    type Inputs = Ref<Reader>;
    fn mount(_: &(), r: &Self::Inputs, a: &Access<'_>) -> Result<Self> {
        a.get(r)?;
        note('g', 0);
        Ok(Self)
    }
    fn retire(&mut self, _: &(), _: &Self::Inputs, _: &Access<'_>) -> Result<Retirement> {
        Ok(Retirement::Ready)
    }
}

#[test]
fn unknown_acquisition_masks_transitive_consumers_not_independent_owners() -> Result<()> {
    let inject = State::new(false);
    let mut app = App::new(|s| {
        let p = s.resource::<Native>("p", Spec(1, Handover::Exclusive), ())?;
        let r = s.resource::<Reader>("reader", (), p.clone())?;
        let g = s.resource::<Grandchild>("grandchild", (), r.clone())?;
        let independent = s.resource::<Native>("z", Spec(9, Handover::Exclusive), ())?;
        if s.read(&inject) {
            s.resource::<UnknownMount>("unknown", (), p.clone())?;
        }
        Ok((p, r, g, independent))
    });
    app.flush()?;
    let (p, r, g, z) = app.output().unwrap().clone();
    trace();
    assert!(app.set(&inject, true).is_err());
    assert!(app.get(&p).is_err());
    assert!(app.get(&r).is_err());
    assert!(
        app.get(&g).is_err(),
        "transitive consumers cannot run against masked dependencies"
    );
    assert_eq!(app.get(&z)?.0, 9);
    assert!(app.shutdown().is_err());
    assert!(!trace().contains(&('-', 1)));
    Ok(())
}

#[test]
fn old_retirement_completion_error_is_scoped_to_issuing_generation() -> Result<()> {
    let desired = State::new(1u32);
    let add = State::new(false);
    let mut app = App::new(|s| {
        let v = s.read(&desired);
        let p = s.resource::<Native>("p", Spec(v, Handover::Parallel), ())?;
        let r = if s.read(&add) {
            Some(s.resource::<Reader>("r", (), p.clone())?)
        } else {
            None
        };
        Ok((p, r))
    });
    app.flush()?;
    let p = app.output().unwrap().0.clone();
    let old = app.runtime().stamp(&p)?;
    RETIRE.with(|x| x.set(Some(1)));
    app.set(&desired, 2)?;
    let op = ticket();
    assert_eq!(op.generation(), old.generation());
    assert!(app.complete(op.complete(Err(Error::new("old native failure"))))?);
    assert!(!app.complete(op.complete(Ok(())))?);
    assert!(app.set(&add, true).is_err());
    assert_eq!(app.get(app.output().unwrap().1.as_ref().unwrap())?.0, 2);
    assert!(app.runtime().fault_at(&p).is_none());
    RETIRE.with(|x| x.set(None));
    app.shutdown()?;
    Ok(())
}

struct DropUncertain(u32);
impl Drop for DropUncertain {
    fn drop(&mut self) {
        if self.0 == 1 {
            panic!("unknown native drop");
        }
    }
}
impl Resource for DropUncertain {
    type Props = u32;
    type Inputs = ();
    fn mount(v: &u32, _: &(), _: &Access<'_>) -> Result<Self> {
        note('+', *v);
        Ok(Self(*v))
    }
    fn handover(_: &u32, _: &u32) -> Handover {
        Handover::Parallel
    }
    fn retire(&mut self, _: &u32, _: &(), _: &Access<'_>) -> Result<Retirement> {
        note('-', self.0);
        Ok(Retirement::Ready)
    }
}

#[test]
fn historical_unknown_drop_still_occupies_physical_capacity() -> Result<()> {
    let desired = State::new(1u32);
    let mut app = App::new(|s| {
        let v = s.read(&desired);
        s.resource::<DropUncertain>("p", v, ())
    });
    app.flush()?;
    let p = app.output().unwrap().clone();
    let old = app.runtime().stamp(&p)?;
    assert!(app.set(&desired, 2).is_err());
    assert_eq!(app.get(&p)?.0, 2);
    assert!(app.runtime().fault_generation(&old).is_some());
    assert!(app.set(&desired, 3).is_err());
    assert!(!trace().contains(&('+', 3)));
    assert!(app.shutdown().is_err());
    assert!(!app.runtime().retirement_certified());
    Ok(())
}

#[test]
fn old_observation_failure_cannot_veto_independent_preparing_successor() -> Result<()> {
    let desired = State::new(1u32);
    let mut app = App::new(|s| {
        let v = s.read(&desired);
        s.resource::<Native>("p", Spec(v, Handover::Parallel), ())
    });
    app.flush()?;
    let p = app.output().unwrap().clone();
    let old = app.runtime().stamp(&p)?;
    READY.with(|f| f.set(Some(2)));
    app.set(&desired, 2)?;
    let ready = ticket();
    READ_FAIL.with(|f| f.set(Some(1)));
    assert!(app.poll().is_err());
    assert!(app.get(&p).is_err());
    assert!(app.complete(ready.complete(Ok(())))?);
    assert!(app.flush().is_err());
    assert_eq!(app.get(&p)?.0, 2);
    assert!(app.runtime().fault_generation(&old).is_some());
    assert!(app.runtime().fault_at(&p).is_none());
    app.shutdown()?;
    Ok(())
}

#[test]
fn mounted_generation_reuses_the_validated_declaration() -> Result<()> {
    thread_local! {
        static CLAIMS: Cell<u32> = const { Cell::new(0) };
        static CLONES: Cell<u32> = const { Cell::new(0) };
    }
    #[derive(Eq, PartialEq)]
    struct Config(u32);
    impl Clone for Config {
        fn clone(&self) -> Self {
            CLONES.with(|n| n.set(n.get() + 1));
            Self(self.0)
        }
    }
    struct Owner(u32);
    impl Resource for Owner {
        type Props = Config;
        type Inputs = ();
        fn exclusive(_: &Config) -> Option<ExclusiveKey> {
            CLAIMS.with(|n| n.set(n.get() + 1));
            Some(ExclusiveKey::of::<Self>(1))
        }
        fn mount(p: &Config, _: &(), _: &Access<'_>) -> Result<Self> {
            Ok(Self(p.0))
        }
        const UPDATE: Option<Update<Self>> = Some(Update {
            accepts: |_, _| true,
            apply: |this, p, _, _| {
                this.0 = p.0;
                Ok(())
            },
        });
        fn retire(&mut self, p: &Config, _: &(), _: &Access<'_>) -> Result<Retirement> {
            assert_eq!(self.0, p.0);
            Ok(Retirement::Ready)
        }
    }
    let state = State::new(1);
    let mut app = App::new(|s| {
        let p = Config(s.read(&state));
        s.resource::<Owner>("owner", p, ())
    });
    app.flush()?;
    app.set(&state, 2)?;
    app.flush()?;
    app.shutdown()?;
    assert_eq!(CLAIMS.with(Cell::get), 2);
    assert_eq!(CLONES.with(Cell::get), 0);
    Ok(())
}

#[test]
fn invalidation_matches_forward_reference_for_reverse_sorted_keys() -> Result<()> {
    struct Chain;
    impl Resource for Chain {
        type Props = bool;
        type Inputs = (Option<Ref<Self>>, Option<Identity<Self>>);
        fn mount(_: &bool, _: &Self::Inputs, _: &Access<'_>) -> Result<Self> {
            Ok(Self)
        }
        const UPDATE: Option<Update<Self>> = Some(Update {
            accepts: |_, _| true,
            apply: |_, _, _, _| {
                Ok(())
            },
        });
        fn retire(&mut self, _: &bool, _: &Self::Inputs, _: &Access<'_>) -> Result<Retirement> {
            Ok(Retirement::Ready)
        }
    }
    for edges in 0..32 {
        for edits in 0..64 {
            let state = State::new(0);
            let mut app = App::new(|s| {
                let mask = s.read(&state);
                let mut refs: Vec<Ref<Chain>> = vec![];
                for (i, name) in ["z", "y", "x", "c", "b", "a"].iter().enumerate() {
                    let parent = refs.last().cloned();
                    let inputs = if i > 0 && edges & (1 << (i - 1)) != 0 {
                        (parent, None)
                    } else {
                        (None, parent.map(Identity::new))
                    };
                    refs.push(s.resource::<Chain>(name, mask & (1 << i) != 0, inputs)?);
                }
                Ok(refs)
            });
            app.flush()?;
            let stamps = |refs: &[Ref<Chain>], rt: &Runtime| {
                refs.iter().map(|r| rt.stamp(r)).collect::<Result<Vec<_>>>()
            };
            let before = stamps(app.output().unwrap(), app.runtime())?;
            app.set(&state, edits)?;
            let after = stamps(app.output().unwrap(), app.runtime())?;
            // The first strict edge out of an edited node cuts the chain.
            // Every node beyond that cut must bind a new physical parent.
            let cut = (0..5).find(|i| edits & edges & (1 << i) != 0);
            for (i, (a, b)) in before.iter().zip(after).enumerate() {
                let replaced = cut.is_some_and(|j| i > j);
                assert_eq!(a.generation() != b.generation(), replaced);
                assert_eq!(b.revision() != a.revision(), !replaced && edits & (1 << i) != 0);
            }
            app.shutdown()?;
        }
    }
    Ok(())
}

#[test]
fn withdrawal_after_observation_failure_requires_retirement_evidence() -> Result<()> {
    for uncertain in [false, true] {
        let enabled = State::new(true);
        let mut app = App::new(|s| {
            let steady = s.resource::<Native>("steady", Spec(7, Handover::Exclusive), ())?;
            if s.read(&enabled) {
                s.resource::<Native>("optional", Spec(1, Handover::Exclusive), ())?;
            }
            Ok(steady)
        });
        app.flush()?;
        let steady = app.output().unwrap().clone();
        let before = app.runtime().stamp(&steady)?;
        trace();
        READ_FAIL.with(|f| f.set(Some(1)));
        assert!(app.poll().is_err());
        assert!(app.flush().is_err());
        assert!(trace().is_empty());
        READ_FAIL.with(|f| f.set(None));
        if uncertain {
            RETIRE_FAIL.with(|f| f.set(Some(1)));
            assert!(app.set(&enabled, false).is_err());
            RETIRE_FAIL.with(|f| f.set(None));
            assert!(app.flush().is_err());
            assert!(trace().is_empty());
        } else {
            assert_eq!(app.set(&enabled, false)?, Status::Stable);
            assert_eq!(trace(), [('-', 1)]);
            assert_eq!(app.set(&enabled, true)?, Status::Stable);
            assert_eq!(trace(), [('+', 1)]);
        }
        assert_eq!(app.runtime().stamp(&steady)?, before);
        assert_eq!(app.shutdown()?, Status::Stable);
        assert!(app.runtime().retirement_certified());
    }
    Ok(())
}

// Four events, all words of length six. The reference has no graph, tickets
// or generations. It predicts native effects and admission from desired
// membership and a latched observation fault, including duplicate snapshots.
#[test]
fn dynamic_membership_matches_reference() -> Result<()> {
    for word in 0..4096 {
        let desired = State::new(0);
        let mut app = App::new(|s| {
            let primary = s.resource::<Native>("primary", Spec(9, Handover::Exclusive), ())?;
            let value = s.read(&desired);
            let optional = (value != 0)
                .then(|| s.resource::<Native>("optional", Spec(value, Handover::Exclusive), ()))
                .transpose()?;
            Ok((primary, optional))
        });
        app.flush()?;
        let primary = app.output().unwrap().0.clone();
        let stamp = app.runtime().stamp(&primary)?;
        trace();
        let mut live = 0;
        let mut fault = false;
        for i in 0..6 {
            let event = (word >> (2 * i)) & 3;
            let mut effects = Vec::new();
            let result = if event == 3 {
                fault |= live != 0;
                READ_FAIL.with(|f| f.set(Some(live)));
                let result = app.poll();
                READ_FAIL.with(|f| f.set(None));
                result
            } else {
                if event == 0 { fault = false; }
                if !fault && event != live {
                    if live != 0 { effects.push(('-', live)); }
                    if event != 0 { effects.push(('+', event)); }
                    live = event;
                }
                app.set(&desired, event)
            };
            assert_eq!(result.is_err(), fault, "{word:o} at {i}");
            assert_eq!(trace(), effects, "{word:o} at {i}");
            let actual = app.output().unwrap().1.as_ref().and_then(|r| app.get(r).ok());
            assert_eq!(actual.map(|n| n.0), (!fault && live != 0).then_some(live));
            assert_eq!(app.runtime().stamp(&primary)?, stamp);
        }
        assert_eq!(app.shutdown()?, Status::Stable);
        assert!(app.runtime().retirement_certified());
    }
    Ok(())
}
