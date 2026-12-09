//! Public desired-state interface. Tests deliberately permute declaration order.
use splitcast_zero_reactive::*;
use std::cell::{Cell, RefCell};

thread_local! {
    static TRACE: RefCell<Vec<(char, &'static str)>> = const { RefCell::new(vec![]) };
    static WAIT: Cell<Option<&'static str>> = const { Cell::new(None) };
    static FAIL: Cell<Option<&'static str>> = const { Cell::new(None) };
}
fn note(event: char, name: &'static str) { TRACE.with(|t| t.borrow_mut().push((event,name))); }
fn trace() -> Vec<(char,&'static str)> { TRACE.with(|t| std::mem::take(&mut *t.borrow_mut())) }
struct Device(&'static str);
impl Resource for Device {
    type Props = &'static str;
    type Inputs = ();
    fn mount(name: &Self::Props, _: &(), _: &Access<'_>) -> Result<Self> {
        note('+',name); Ok(Self(name))
    }
    fn ready(&mut self, _: &Self::Props, _: &Self::Inputs, _: &Access<'_>) -> Result<Readiness> {
        Ok(if WAIT.with(Cell::get)==Some(self.0) { Readiness::Pending } else { Readiness::Ready })
    }
    fn retire(&mut self, _: &Self::Props, _: &Self::Inputs, _: &Access<'_>) -> Result<Retirement> {
        if FAIL.with(Cell::get)==Some(self.0) { return Err(Error::new("injected retire")); }
        if WAIT.with(Cell::get)==Some(self.0) { return Ok(Retirement::Pending); }
        note('-',self.0); Ok(Retirement::Ready)
    }
}
const A: Slot<Device> = Slot::new("a");
const B: Slot<Device> = Slot::new("b");
const C: Slot<Device> = Slot::new("c");

#[test]
fn startup_and_retirement_are_independent_of_declaration_order() -> Result<()> {
    let active = State::new(true);
    let mut app = App::new(|s| {
        let enabled = s.read(&active);
        // B must follow A during BOTH startup and retirement.
        s.declare(enabled.then(|| (
            B.with(&"b", ()).start_after(A).retire_after(A),
            C.with(&"c", ()).start_after(B).retire_after(B),
            A.with(&"a", ()),
        )))
    });
    app.flush()?;
    assert_eq!(trace(), [('+',"a"),('+',"b"),('+',"c")]);
    assert_eq!(app.get_slot(B)?.0, "b");
    assert_eq!(app.render_count(),1);
    app.set(&active, false)?;
    assert_eq!(trace(), [('-',"a"),('-',"b"),('-',"c")]);
    assert_eq!(app.render_count(),2);
    assert_eq!(app.runtime().mounted_len(),0);
    app.shutdown()?;
    Ok(())
}

#[test]
fn start_only_is_not_a_lifetime_or_invalidation_dependency() -> Result<()> {
    let changed = State::new(false);
    let mut app = App::new(|s| {
        let changed = s.read(&changed);
        s.declare((
            B.with(&"b", ()).start_after(A),
            A.with(&(if changed {"new-a"} else {"a"}), ()),
        ))
    });
    app.flush()?;
    trace();
    app.set(&changed,true)?;
    assert_eq!(trace(), [('-',"a"),('+',"new-a")]);
    assert_eq!(app.get_slot(B)?.0,"b");
    app.shutdown()?;
    trace();
    Ok(())
}

#[test]
fn scheduling_policy_changes_do_not_recreate_retained_hosts() -> Result<()> {
    let reverse = State::new(false);
    let mut app = App::new(|s| {
        let reverse = s.read(&reverse);
        s.declare((
            A.with(&"a", ()).retire_after(B.when(reverse)),
            B.with(&"b", ()).retire_after(A.when(!reverse)),
        ))
    });
    app.flush()?;
    trace();
    app.set(&reverse,true)?;
    assert!(trace().is_empty());
    app.shutdown()?;
    assert_eq!(trace(), [('-',"b"),('-',"a")]);
    Ok(())
}

#[test]
fn validation_rejects_both_lifecycle_cycles_before_any_effect() {
    let mut startup = App::new(|s| s.declare((
        A.with(&"a", ()).start_after(B),
        B.with(&"b", ()).start_after(A),
    )));
    assert!(startup.flush().is_err());
    assert_eq!(startup.runtime().mounted_len(),0);
    let mut retirement = App::new(|s| s.declare((
        A.with(&"a", ()).retire_after(B),
        B.with(&"b", ()).retire_after(A),
    )));
    assert!(retirement.flush().unwrap_err().to_string().contains("retirement graph"));
    assert_eq!(retirement.runtime().mounted_len(),0);
    let mut missing = App::new(|s| s.declare(A.with(&"a", ()).retire_after(B)));
    assert!(missing.flush().unwrap_err().to_string().contains("missing lifecycle predecessor"));
    assert!(trace().is_empty());
}

#[test]
fn explicit_retirement_predecessor_blocks_successor_but_not_independent_hosts() -> Result<()> {
    let mut app = App::new(|s| s.declare((
        A.with(&"a", ()),
        B.with(&"b", ()).retire_after(A),
        C.with(&"c", ()),
    )));
    app.flush()?;
    trace();
    FAIL.with(|f| f.set(Some("a")));
    assert!(app.shutdown().is_err());
    assert_eq!(trace(), [('-',"c")]);
    assert_eq!(app.runtime().mounted_len(),2);
    FAIL.with(|f| f.set(None));
    app.shutdown()?;
    assert_eq!(trace(), [('-',"a"),('-',"b")]);
    Ok(())
}

#[test]
fn pending_start_and_stop_never_execute_ordered_successors() -> Result<()> {
    let active = State::new(true);
    WAIT.with(|w| w.set(Some("a")));
    let mut app = App::new(|s| {
        let enabled = s.read(&active);
        s.declare(enabled.then(|| (
            B.with(&"b", ()).start_after(A).retire_after(A),
            A.with(&"a", ()),
        )))
    });
    assert!(matches!(app.flush()?,Status::Pending(_)));
    assert_eq!(trace(), [('+',"a")]);
    WAIT.with(|w| w.set(None));
    assert_eq!(app.flush()?,Status::Stable);
    assert_eq!(trace(), [('+',"b")]);
    WAIT.with(|w| w.set(Some("a")));
    assert!(matches!(app.set(&active,false)?,Status::Pending(_)));
    assert!(trace().is_empty());
    assert_eq!(app.runtime().mounted_len(),2);
    WAIT.with(|w| w.set(None));
    app.flush()?;
    assert_eq!(trace(), [('-',"a"),('-',"b")]);
    assert_eq!(app.runtime().mounted_len(),0);
    app.shutdown()?;
    Ok(())
}

struct Consumer;
impl Resource for Consumer {
    type Props = ();
    type Inputs = Ref<Device>;
    fn mount(_: &(), input: &Self::Inputs, a: &Access<'_>) -> Result<Self> {
        a.get(input)?; note('+',"consumer"); Ok(Self)
    }
    fn retire(&mut self, _: &Self::Props, _: &Self::Inputs, _: &Access<'_>) -> Result<Retirement> {
        note('-',"consumer"); Ok(Retirement::Ready)
    }
}
const CHILD: Slot<Consumer> = Slot::new("consumer");
#[test]
fn explicit_order_cannot_contradict_native_ownership() {
    let mut app = App::new(|s| s.declare((
        A.with(&"a", ()),
        CHILD.with(&(), A).retire_after(A),
    )));
    assert!(app.flush().unwrap_err().to_string().contains("retirement graph"));
    assert!(trace().is_empty());
}

#[test]
fn repeated_component_scopes_isolate_same_symbolic_slot() -> Result<()> {
    struct ComponentFixture;
    impl Component for ComponentFixture {
        type Props = &'static str;
        type Output = Ref<Device>;
        fn render(s: &mut Scope<'_>, name: Self::Props) -> Result<Self::Output> {
            s.declare(A.with(&name, ()))?;
            s.reference("a")
        }
    }
    let mut app = App::new(|s| Ok((
        s.component::<ComponentFixture>("first","one")?,
        s.component::<ComponentFixture>("second","two")?,
    )));
    app.flush()?;
    let (a,b) = app.output().unwrap();
    assert_eq!(app.get(a)?.0,"one");
    assert_eq!(app.get(b)?.0,"two");
    app.shutdown()?;
    trace();
    Ok(())
}
