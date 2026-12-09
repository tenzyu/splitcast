use splitcast_zero_reactive::*;
use std::cell::{Cell, RefCell};

thread_local! {
    static PENDING: Cell<bool> = const { Cell::new(false) };
    static DRAIN: Cell<bool> = const { Cell::new(false) };
    static TRACE: RefCell<Vec<(char, &'static str)>> = const { RefCell::new(Vec::new()) };
}
fn note(op: char, name: &'static str) { TRACE.with(|t| t.borrow_mut().push((op, name))); }
fn take() -> Vec<(char, &'static str)> { TRACE.with(|t| std::mem::take(&mut *t.borrow_mut())) }
struct Device(&'static str);
impl Resource for Device {
    type Props = &'static str;
    type Inputs = ();
    fn mount(name: &Self::Props, _: &(), _: &Access<'_>) -> Result<Self> {
        note('+', name);
        Ok(Self(name))
    }
    fn ready(&mut self, _: &Self::Props, _: &(), _: &Access<'_>) -> Result<Readiness> {
        Ok(if self.0 == "a" && PENDING.with(Cell::get) { Readiness::Pending } else { Readiness::Ready })
    }
    fn retire(&mut self, _: &Self::Props, _: &(), _: &Access<'_>) -> Result<Retirement> {
        if self.0 == "a" && DRAIN.with(Cell::get) { return Ok(Retirement::Pending); }
        note('-', self.0);
        Ok(Retirement::Ready)
    }
}
struct Consumer;
impl Resource for Consumer {
    type Props = ();
    type Inputs = Ref<Device>;
    fn mount(_: &(), d: &Self::Inputs, a: &Access<'_>) -> Result<Self> {
        a.get(d)?;
        note('+', "consumer");
        Ok(Self)
    }
    fn retire(&mut self, _: &(), d: &Self::Inputs, a: &Access<'_>) -> Result<Retirement> {
        a.get(d)?;
        note('-', "consumer");
        Ok(Retirement::Ready)
    }
}
const A: Slot<Device> = Slot::new("a");
const Z: Slot<Device> = Slot::new("z");
const CHILD: Slot<Consumer> = Slot::new("consumer");
const B: Slot<Device> = Slot::new("b");

#[test]
fn a_pending_owner_does_not_block_independent_mount() -> Result<()> {
    PENDING.with(|p| p.set(true));
    let mut app = App::new(|s| s.declare((A.with(&"a", ()), Z.with(&"z", ()), CHILD.with(&(), A))));
    assert!(matches!(app.flush()?, Status::Pending(_)));
    assert_eq!(take(), [('+', "a"), ('+', "z")]);
    assert_eq!(app.runtime().mounted_len(), 2);
    PENDING.with(|p| p.set(false));
    app.flush()?;
    assert_eq!(take(), [('+', "consumer")]);
    app.shutdown()?;
    Ok(())
}

#[test]
fn a_pending_retirement_blocks_only_its_predecessor_closure() -> Result<()> {
    // Explicit retirement order a -> b has no ownership edge to z.
    let active = State::new(true);
    let mut app = App::new(|s| {
        let enabled = s.read(&active);
        s.declare(enabled.then(|| (A.with(&"a", ()), B.with(&"b", ()).retire_after(A), Z.with(&"z", ()))))
    });
    app.flush()?;
    take();
    DRAIN.with(|p| p.set(true));
    assert!(matches!(app.set(&active, false)?, Status::Pending(_)));
    let trace = take();
    assert!(trace.contains(&('-', "z")));
    assert!(!trace.contains(&('-', "b")));
    assert_eq!(app.runtime().mounted_len(), 2);
    DRAIN.with(|p| p.set(false));
    app.flush()?;
    assert_eq!(take(), [('-', "a"), ('-', "b")]);
    app.shutdown()?;
    Ok(())
}

struct Mutable(u32);
impl Resource for Mutable {
    type Props = u32;
    type Inputs = ();
    fn mount(p: &u32, _: &(), _: &Access<'_>) -> Result<Self> { Ok(Self(*p)) }
    fn change(old: &u32, new: &u32) -> Change {
        if old / 10 == new / 10 { Change::Update } else { Change::Replace }
    }
    fn update(&mut self, p: &u32, _: &(), _: &Access<'_>) -> Result<()> {
        self.0 = *p;
        note('u', "mutable");
        Ok(())
    }
    fn observe(&self, _: &u32, _: &(), _: &Access<'_>) -> Result<Health> {
        note('o', "mutable");
        Ok(Health::Current)
    }
    fn retire(&mut self, _: &u32, _: &(), _: &Access<'_>) -> Result<Retirement> {
        Ok(Retirement::Ready)
    }
}
const MUTABLE: Slot<Mutable> = Slot::new("mutable");
struct ReadRevision;
impl Resource for ReadRevision {
    type Props = u32;
    type Inputs = Identity<Mutable>;
    fn mount(expected: &u32, input: &Self::Inputs, a: &Access<'_>) -> Result<Self> {
        assert_eq!(a.get(input.reference())?.0, *expected, "must not acquire using an old committed revision");
        note('+', "revision-reader");
        Ok(Self)
    }
    fn retire(&mut self, _: &u32, _: &Self::Inputs, _: &Access<'_>) -> Result<Retirement> { Ok(Retirement::Ready) }
}
const READER: Slot<ReadRevision> = Slot::new("reader");

#[test]
fn pending_predecessor_does_not_publish_a_stale_revision_to_a_new_consumer() -> Result<()> {
    let desired = State::new(false);
    let mut app = App::new(|s| {
        let changed = s.read(&desired);
        s.declare((
            changed.then(|| A.with(&"a", ())),
            MUTABLE.with(&u32::from(changed), ()).start_after(A.when(changed)),
            changed.then(|| READER.with(&1, MUTABLE.identity())),
        ))
    });
    app.flush()?;
    PENDING.with(|p| p.set(true));
    assert!(matches!(app.set(&desired, true)?, Status::Pending(_)));
    assert_eq!(take(), [('+', "a")]);
    PENDING.with(|p| p.set(false));
    app.flush()?;
    assert_eq!(take(), [('u', "mutable"), ('+', "revision-reader")]);
    app.shutdown()?;
    Ok(())
}

#[test]
fn generation_stamps_reject_old_revisions_replacements_and_other_apps() -> Result<()> {
    let desired = State::new(0);
    let mut app = App::new(|s| {
        let value = s.read(&desired);
        s.resource::<Mutable>("mutable", value, ())
    });
    app.flush()?;
    let logical = app.output().unwrap().clone();
    let initial = app.runtime().stamp(&logical)?;
    assert_eq!(initial.revision(), 0);
    app.set(&desired, 1)?;
    let updated = app.runtime().stamp(&logical)?;
    assert_eq!(initial.generation(), updated.generation());
    assert_eq!(updated.revision(), 1);
    take();
    assert_eq!(app.observe_at(&initial)?, None);
    assert!(take().is_empty());
    assert_eq!(app.observe_at(&updated)?, Some(Status::Stable));
    assert_eq!(take(), [('o', "mutable")]);
    app.set(&desired, 10)?;
    let replaced = app.runtime().stamp(&logical)?;
    assert_ne!(updated.generation(), replaced.generation());
    assert_eq!(replaced.revision(), 0);
    assert_eq!(app.observe_at(&updated)?, None);
    let mut other = App::new(|s| s.resource::<Mutable>("mutable", 10, ()));
    other.flush()?;
    assert_eq!(other.observe_at(&replaced)?, None);
    other.shutdown()?;
    app.shutdown()?;
    Ok(())
}

#[test]
fn equal_derived_values_do_not_validate_or_commit_again() -> Result<()> {
    let input = State::new(0u32);
    let mut app = App::new(|s| {
        let derived = s.read(&input) / 10;
        s.resource::<Mutable>("mutable", derived, ())
    });
    app.flush()?;
    let stamp = app.runtime().stamp(app.output().unwrap())?;
    for v in 1..10 { app.set(&input, v)?; }
    assert_eq!(app.render_count(), 10);
    assert_eq!(app.validation_count(), 1);
    assert_eq!(app.commit_count(), 1);
    assert!(app.runtime().is_current(&stamp));
    assert!(take().is_empty());
    app.set(&input, 10)?;
    assert_eq!(app.validation_count(), 1, "props-only change reuses order");
    assert_eq!(app.commit_count(), 2);
    assert_eq!(take(), [('u', "mutable")]);
    app.shutdown()?;
    Ok(())
}


// Reference interpreter for a dependency pair and an independent owner.
// It stores physical presence and publication as independent facts. No
// topology sorting, phase enum, or production reconciliation code is used.
#[derive(Default)]
struct Reference {
    a: bool,
    published: bool,
    draining: bool,
    consumer: bool,
    z: bool,
}
impl Reference {
    fn step(&mut self, want_a: bool, want_z: bool, wait: bool, drain: bool)
        -> (bool, Vec<(char, &'static str)>)
    {
        let mut events = vec![];
        if self.consumer && !want_a {
            self.consumer = false;
            events.push(('-', "consumer"));
        }
        let removing_a = self.a && (!want_a || self.draining);
        if removing_a {
            self.published = false;
            self.draining = true;
            if !drain {
                self.a = false;
                self.draining = false;
                events.push(('-', "a"));
            }
        }
        if self.z && !want_z {
            self.z = false;
            events.push(('-', "z"));
        }
        if self.draining { return (true, events); }
        if want_a {
            if !self.a {
                self.a = true;
                events.push(('+', "a"));
            }
            self.published |= !wait;
            if self.published && !self.consumer {
                self.consumer = true;
                events.push(('+', "consumer"));
            }
        }
        if want_z && !self.z {
            self.z = true;
            events.push(('+', "z"));
        }
        (self.a && !self.published, events)
    }
}

#[test]
fn bounded_graph_traces_match_reference() -> Result<()> {
    for sequence in 0..16usize.pow(3) {
        PENDING.with(|p| p.set(false));
        DRAIN.with(|p| p.set(false));
        let mut reference = Reference::default();
        let desired = State::new((false, false));
        let mut app = App::new(|s| {
            let (a,z) = s.read(&desired);
            s.declare((a.then(|| (A.with(&"a", ()), CHILD.with(&(), A))),
                z.then(|| Z.with(&"z", ()))))
        });
        app.flush()?;
        take();
        let mut actions = sequence;
        for step in 0..3 {
            let action = actions % 16;
            actions /= 16;
            let want_a = action & 1 != 0;
            let want_z = action & 2 != 0;
            let wait = action & 4 != 0;
            let drain = action & 8 != 0;
            PENDING.with(|p| p.set(wait));
            DRAIN.with(|p| p.set(drain));
            let (pending, mut expected) = reference.step(want_a, want_z, wait, drain);
            let status = app.set(&desired, (want_a, want_z))?;
            let mut actual = take();
            // Independent effects commute; the safety obligations of the
            // consumer are checked by its actual typed native access.
            expected.sort_unstable();
            actual.sort_unstable();
            assert_eq!(actual, expected, "sequence {sequence} step {step}");
            assert_eq!(matches!(status, Status::Pending(_)), pending,
                "sequence {sequence} step {step}");
            assert_eq!(app.runtime().mounted_len(),
                usize::from(reference.a) + usize::from(reference.consumer) + usize::from(reference.z));
        }
        PENDING.with(|p| p.set(false));
        DRAIN.with(|p| p.set(false));
        app.set(&desired, (false, false))?;
        assert_eq!(app.runtime().mounted_len(), 0);
        app.shutdown()?;
    }
    Ok(())
}

struct PanicDrop;
impl Resource for PanicDrop {
    type Props = ();
    type Inputs = Ref<Device>;
    fn mount(_: &(), d: &Self::Inputs, a: &Access<'_>) -> Result<Self> {
        a.get(d)?;
        Ok(Self)
    }
    fn retire(&mut self, _: &(), _: &Self::Inputs, _: &Access<'_>) -> Result<Retirement> {
        Ok(Retirement::Ready)
    }
}
impl Drop for PanicDrop {
    fn drop(&mut self) { panic!("injected destructor failure"); }
}

#[test]
fn destructor_failure_preserves_protection_across_compensation_attempts() -> Result<()> {
    let mut app = App::new(|s| {
        let a = s.resource::<Device>("a", "a", ())?;
        s.resource::<Device>("z", "z", ())?;
        s.resource::<PanicDrop>("panic", (), a)
    });
    app.flush()?;
    take();
    assert!(app.shutdown().is_err());
    assert_eq!(take(), [('-', "z")]);
    assert_eq!(app.runtime().mounted_len(), 1);
    assert!(app.shutdown().is_err());
    assert!(take().is_empty());
    assert_eq!(app.runtime().mounted_len(), 1);
    Ok(())
}

struct EncapsulatedDevice;
impl Component for EncapsulatedDevice {
    type Props = &'static str;
    type Output = Ref<Device>;
    fn render(scope: &mut Scope<'_>, name: &'static str) -> Result<Self::Output> {
        scope.resource::<Device>("private", name, ())
    }
}

#[test]
fn component_reordering_does_not_recreate_exported_capabilities() -> Result<()> {
    let reversed = State::new(false);
    let mut app = App::new(|scope| {
        let swap = scope.read(&reversed);
        let (a,z) = if swap {
            let z = scope.component::<EncapsulatedDevice>("z", "z")?;
            let a = scope.component::<EncapsulatedDevice>("a", "a")?;
            (a,z)
        } else {
            let a = scope.component::<EncapsulatedDevice>("a", "a")?;
            let z = scope.component::<EncapsulatedDevice>("z", "z")?;
            (a,z)
        };
        scope.require_ready(&z, &a)?;
        scope.require_retired(&a, &z)?;
        Ok((a,z))
    });
    app.flush()?;
    let (a,z) = app.output().unwrap();
    let old_a = app.runtime().stamp(a)?;
    let old_z = app.runtime().stamp(z)?;
    assert_eq!(take(), [('+', "a"), ('+', "z")]);
    app.set(&reversed, true)?;
    assert!(take().is_empty());
    assert!(app.runtime().is_current(&old_a));
    assert!(app.runtime().is_current(&old_z));
    assert_eq!(app.validation_count(), 1);
    assert_eq!(app.commit_count(), 1);
    app.shutdown()?;
    assert_eq!(take(), [('-', "z"), ('-', "a")]);
    Ok(())
}
