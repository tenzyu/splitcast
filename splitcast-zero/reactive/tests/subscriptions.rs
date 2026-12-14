use splitcast_zero_reactive::*;
use std::cell::Cell;

#[test]
fn direct_reads_switch_sources_and_are_local_to_each_app() -> Result<()> {
    let pick = State::new(true);
    let x = State::new(0);
    let y = State::new(10);
    let mut a = App::new(|_| Ok(if pick.get() { x.get() } else { y.get() }));
    let mut b = App::new(|_| Ok(x.get()));
    a.flush()?;
    b.flush()?;
    a.set(&x, 1)?;
    assert_eq!(a.output(), Some(&1));
    b.flush()?;
    assert_eq!(b.output(), Some(&1));
    a.set(&pick, false)?;
    let before = a.render_count();
    a.set(&x, 2)?;
    assert_eq!(a.render_count(), before);
    b.flush()?;
    assert_eq!(b.output(), Some(&2));
    a.set(&y, 11)?;
    assert_eq!(a.output(), Some(&11));
    Ok(())
}

struct Device(u32);
impl Resource for Device {
    type Props = u32;
    type Inputs = Option<Ref<Device>>;
    fn mount(p: &u32, _: &Self::Inputs, _: &Access<'_>) -> Result<Self> {
        Ok(Self(*p))
    }
    fn retire(&mut self, _: &u32, _: &Self::Inputs, _: &Access<'_>) -> Result<Retirement> {
        Ok(Retirement::Ready)
    }
}
struct Leaf;
impl Component for Leaf {
    type Props = State<u32>;
    type Output = Ref<Device>;
    fn render(s: &mut Scope<'_>, state: State<u32>) -> Result<Self::Output> {
        let value = state.get();
        let missing = (value == 99).then(|| s.reference("missing")).transpose()?;
        if value == 100 {
            panic!("injected")
        }
        if value % 2 == 1 {
            s.resource::<Device>("optional", value, None)?;
        }
        s.resource::<Device>("host", value, missing)
    }
}
struct Parent;
impl Component for Parent {
    type Props = State<u32>;
    type Output = Ref<Device>;
    fn render(s: &mut Scope<'_>, p: Self::Props) -> Result<Self::Output> {
        s.component::<Leaf>("leaf", p)
    }
}

#[test]
fn local_edits_patch_ancestors_and_rejected_topologies_are_atomic() -> Result<()> {
    let state = State::new(0);
    let show = State::new(true);
    let tick = State::new(0);
    let roots = Cell::new(0);
    let mut app = App::new(|s| {
        roots.set(roots.get() + 1);
        tick.get();
        show.get()
            .then(|| s.component::<Parent>("p", state.clone()))
            .transpose()
    });
    app.flush()?;
    let device = app.output().unwrap().clone().unwrap();
    for value in [2, 3, 5, 6] {
        app.set(&state, value)?;
        assert_eq!(app.get(&device)?.0, value);
        assert_eq!(app.runtime().mounted_len(), 1 + (value % 2) as usize);
        assert_eq!(roots.get(), 1);
    }
    app.set(&tick, 1)?;
    assert_eq!(app.get(&device)?.0, 6);
    let stamp = app.runtime().stamp(&device)?;
    assert!(app.set(&state, 99).is_err());
    assert!(app.flush().is_err());
    assert_eq!(app.runtime().stamp(&device)?, stamp);
    assert!(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| app.set(&state, 100))).is_err()
    );
    app.set(&state, 7)?;
    assert_eq!(app.get(&device)?.0, 7);
    state.set(100);
    app.set(&show, false)?;
    assert!(app.runtime().retirement_certified());
    let before = roots.get();
    app.set(&state, 9)?;
    assert_eq!(roots.get(), before);
    Ok(())
}

struct Parity;
impl Component for Parity {
    type Props = State<u32>;
    type Output = bool;
    fn render(_: &mut Scope<'_>, p: Self::Props) -> Result<bool> {
        Ok(p.get().is_multiple_of(2))
    }
}

#[test]
fn equal_output_stops_propagation_and_changed_output_reaches_root() -> Result<()> {
    let n = State::new(0);
    let mut app = App::new(|s| s.component::<Parity>("parity", n.clone()));
    app.flush()?;
    app.set(&n, 2)?;
    assert_eq!(app.render_count(), 1);
    app.set(&n, 3)?;
    assert_eq!(app.output(), Some(&false));
    assert_eq!(app.render_count(), 2);
    Ok(())
}

#[test]
fn nested_app_and_failed_render_restore_the_outer_listener() -> Result<()> {
    let inner = State::new(0);
    let outer = State::new(0);
    let mut a = App::new(|_| {
        let mut b = App::new(|_| Ok(inner.get()));
        b.flush()?;
        Ok(outer.get())
    });
    a.flush()?;
    a.set(&inner, 1)?;
    assert_eq!(a.render_count(), 1);
    a.set(&outer, 2)?;
    assert_eq!(a.output(), Some(&2));
    Ok(())
}

#[test]
fn unconsumed_results_do_not_invalidate_parent_and_subscription_can_change() -> Result<()> {
    let values: Vec<_> = (0..4096).map(|_| State::new(0)).collect();
    let consume = State::new(false);
    let visits = Cell::new(0);
    let mut app = App::new(|s| {
        let mut out = None;
        for (i, input) in values.iter().enumerate() {
            visits.set(visits.get() + 1);
            let name = i.to_string();
            if i == 4095 && consume.get() {
                out = Some(s.component::<Parity>(&name, input.clone())?);
            } else {
                s.include::<Parity>(&name, input.clone())?;
            }
        }
        Ok(out)
    });
    app.flush()?;
    visits.set(0);
    app.set(&values[4095], 1)?;
    assert_eq!(visits.get(), 0);
    app.set(&consume, true)?;
    assert_eq!(app.output(), Some(&Some(false)));
    app.set(&values[4095], 2)?;
    assert_eq!(app.output(), Some(&Some(true)));
    Ok(())
}

// Compare against pure recomputation over 4^5 successive snapshots. Both
// readers can change in one batch. An unrelated root edit must also see
// the latest cached child graphs, including removed optional resources.
#[test]
fn local_membership_matches_fresh_evaluation() -> Result<()> {
    for mut word in 0..1024 {
        let a = State::new(0);
        let b = State::new(0);
        let tick = State::new(0);
        let mut app = App::new(|s| {
            tick.get();
            Ok((
                s.component::<Parent>("a", a.clone())?,
                s.component::<Parent>("b", b.clone())?,
            ))
        });
        app.flush()?;
        for i in 1..=5 {
            let (x, y) = (word & 1, (word >> 1) & 1);
            word >>= 2;
            a.set(x);
            b.set(y);
            app.step()?.require_stable()?;
            if i % 2 == 0 {
                app.set(&tick, i)?;
            }
            let (left, right) = app.output().unwrap();
            assert_eq!((app.get(left)?.0, app.get(right)?.0), (x, y));
            assert_eq!(app.runtime().mounted_len(), (2 + x + y) as usize);
        }
        app.shutdown()?;
    }
    Ok(())
}

#[test]
fn a_changed_export_can_remove_another_dirty_reader_before_it_runs() -> Result<()> {
    for (gate, child) in [("z", "a"), ("a", "z")] {
        let enabled = State::new(0);
        let value = State::new(1);
        let mut app = App::new(|s| {
            if s.component::<Parity>(gate, enabled.clone())? {
                s.include::<Leaf>(child, value.clone())?;
            }
            Ok(())
        });
        app.step()?.require_stable()?;
        assert_eq!(app.runtime().mounted_len(), 2);
        enabled.set(1);
        value.set(100); // Evaluating the withdrawn leaf would panic.
        app.step()?.require_stable()?;
        assert!(app.runtime().retirement_certified());
    }
    Ok(())
}

#[test]
fn independent_included_leaves_still_coalesce_without_replaying_the_parent() -> Result<()> {
    let a = State::new(0);
    let b = State::new(0);
    let mut app = App::new(|s| {
        s.include::<Leaf>("a", a.clone())?;
        s.include::<Leaf>("b", b.clone())
    });
    app.flush()?;
    a.set(100);
    a.set(1);
    b.set(1);
    app.step()?.require_stable()?;
    assert_eq!(app.runtime().mounted_len(), 4);
    assert_eq!(app.render_count(), 1);
    app.shutdown()?;
    Ok(())
}
