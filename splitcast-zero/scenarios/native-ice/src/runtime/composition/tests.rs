use super::*;
use splitcast_zero_reactive::{Access, App, Consume, Error, Readiness, Ref, Resource, Retirement, State, Status};
use splitcast_zero_reactive::Result as HostResult;
use std::cell::{Cell, RefCell};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role { Journal, Peer, Display, Authorization, Epoch, Serial, Source, Link, Recorder, Production, Sender, Audio }
use Role::*;
const ALL: [Role; 12] = [Journal, Peer, Display, Authorization, Epoch, Serial, Source, Link, Recorder, Production, Sender, Audio];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event { Mount(Role), Retire(Role), Pending(Role) }
thread_local! {
    static TRACE: RefCell<Vec<Event>> = const { RefCell::new(vec![]) };
    static FAIL: Cell<Option<Role>> = const { Cell::new(None) };
    static RETIRE_FAIL: Cell<Option<Role>> = const { Cell::new(None) };
    static WAIT_READY: Cell<bool> = const { Cell::new(false) };
    static WAIT_RETIRE: Cell<bool> = const { Cell::new(false) };
}
static STOP: AtomicBool = AtomicBool::new(false);
fn note(e: Event) { TRACE.with(|t| t.borrow_mut().push(e)); }
fn trace() -> Vec<Event> { TRACE.with(|t| std::mem::take(&mut *t.borrow_mut())) }
fn reset() {
    trace(); FAIL.with(|x| x.set(None)); RETIRE_FAIL.with(|x| x.set(None)); WAIT_READY.with(|x| x.set(false)); WAIT_RETIRE.with(|x| x.set(false));
}
macro_rules! probe {
    ($name:ident, $role:ident, $inputs:ty) => {
        struct $name;
        impl Resource for $name {
            type Props = Facts;
            type Inputs = $inputs;
            fn mount(_: &Facts, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Self> {
                if FAIL.with(|f| f.get()) == Some($role) { return Err(Error::new(format!("injected {:?}", $role))); }
                note(Event::Mount($role));
                Ok(Self)
            }
            fn ready(&mut self, _: &Access<'_>) -> HostResult<Readiness> {
                if $role == Epoch && WAIT_READY.with(Cell::get) {
                    note(Event::Pending($role)); Ok(Readiness::Pending)
                } else { Ok(Readiness::Ready) }
            }
            fn retire(&mut self, _: &Access<'_>) -> HostResult<Retirement> {
                if RETIRE_FAIL.with(Cell::get) == Some($role) {
                    return Err(Error::new(format!("injected retirement {:?}", $role)));
                }
                if $role == Sender && WAIT_RETIRE.with(Cell::get) {
                    note(Event::Pending($role)); return Ok(Retirement::Pending);
                }
                note(Event::Retire($role));
                Ok(Retirement::Ready)
            }
        }
    }
}
probe!(J, Journal, ());
probe!(P, Peer, ());
probe!(D, Display, Ref<P>);
probe!(C, Authorization, (Ref<D>, Ref<J>));
probe!(E, Epoch, Ref<C>);
probe!(S, Serial, (Ref<C>, Ref<E>));
probe!(V, Source, (Ref<D>, Ref<E>, Ref<S>));
probe!(L, Link, (Ref<V>, Ref<P>, Ref<J>));
probe!(R, Recorder, Ref<P>);
probe!(O, Production, Ref<P>);
probe!(T, Sender, (Ref<V>, Consume<L>, Ref<J>, Ref<E>, Option<Ref<R>>, Option<Ref<O>>));
probe!(A, Audio, (Ref<T>, Ref<S>));
#[derive(Clone)]
struct Mock;
impl Bindings for Mock {
    type Journal = J; type Peer = P; type Display = D; type Authorization = C;
    type Epoch = E; type Serial = S; type Source = V; type Link = L;
    type Recorder = R; type Production = O; type Sender = T; type Audio = A;
}
fn facts(mode: Mode, production: bool) -> Facts {
    Facts::new(Budget::new(3).unwrap(), mode, production.then_some(ProductionBackend::Software), &STOP)
}
fn before(events: &[Event], a: Event, b: Event) {
    let x = events.iter().position(|e| *e == a).unwrap_or_else(|| panic!("missing {a:?}: {events:?}"));
    let y = events.iter().position(|e| *e == b).unwrap_or_else(|| panic!("missing {b:?}: {events:?}"));
    assert!(x < y, "{a:?} must precede {b:?}: {events:?}");
}
#[test]
fn same_operator_graph_completes_all_three_modes() -> HostResult<()> {
    for (profile, mode, production, count) in [Profile::Diagnostic, Profile::Product].into_iter().flat_map(|profile|
        [(Mode::Loopback, false, 10), (Mode::Remote, false, 11), (Mode::Remote, true, 12)]
            .into_iter().map(move |(m,p,c)| (profile,m,p,c))) {
        reset();
        let f = Facts::new(Budget::for_profile(profile, 3).unwrap(), mode,
            production.then_some(ProductionBackend::Software), &STOP);
        let intent = State::new(true);
        let mut app = App::new(|s| {
            let enabled = s.read(&intent);
            s.declare(enabled.then(|| desired::<Mock>(&f)))
        });
        assert_eq!(app.settle(32)?, Status::Stable);
        app.get_slot(Mock::SENDER)?;
        assert_eq!(app.runtime().mounted_len(), count);
        assert_eq!(app.render_count(), 1, "startup needs only one desired evaluation");
        let startup = trace();
        assert_eq!(startup.len(), count);
        before(&startup, Event::Mount(Journal), Event::Mount(Authorization));
        before(&startup, Event::Mount(Peer), Event::Mount(Display));
        before(&startup, Event::Mount(Display), Event::Mount(Authorization));
        before(&startup, Event::Mount(Authorization), Event::Mount(Epoch));
        before(&startup, Event::Mount(Epoch), Event::Mount(Serial));
        before(&startup, Event::Mount(Serial), Event::Mount(Source));
        before(&startup, Event::Mount(Source), Event::Mount(Link));
        before(&startup, Event::Mount(Link), Event::Mount(Sender));
        before(&startup, Event::Mount(Sender), Event::Mount(Audio));
        if mode == Mode::Remote {
            before(&startup, Event::Mount(Link), Event::Mount(Recorder));
            before(&startup, Event::Mount(Recorder), Event::Mount(Sender));
        }
        if production {
            before(&startup, Event::Mount(Recorder), Event::Mount(Production));
            before(&startup, Event::Mount(Production), Event::Mount(Sender));
        }
        app.settle(32)?;
        assert!(trace().is_empty(), "identical desired state must retain everything");
        intent.set(false);
        assert_eq!(app.settle(32)?, Status::Stable);
        assert_eq!(app.runtime().mounted_len(), 0, "empty desired state retires the entire session");
        assert_eq!(app.render_count(), 2, "shutdown needs only one additional desired evaluation");
        app.shutdown()?;
        assert_eq!(app.runtime().mounted_len(), 0);
        let retirement = trace();
        assert_eq!(retirement.len(), count);
        before(&retirement, Event::Retire(Audio), Event::Retire(Sender));
        before(&retirement, Event::Retire(Sender), Event::Retire(Link));
        before(&retirement, Event::Retire(Link), Event::Retire(Source));
        before(&retirement, Event::Retire(Source), Event::Retire(Authorization));
        before(&retirement, Event::Retire(Authorization), Event::Retire(Journal));
        if mode == Mode::Remote {
            before(&retirement, Event::Retire(Link), Event::Retire(Recorder));
            before(&retirement, Event::Retire(Recorder), Event::Retire(Source));
        }
        if production {
            before(&retirement, Event::Retire(Journal), Event::Retire(Production));
            before(&retirement, Event::Retire(Production), Event::Retire(Peer));
        }
    }
    Ok(())
}

#[test]
fn every_mount_failure_compensates_exactly_the_acquired_hosts() -> HostResult<()> {
    for failed in ALL {
        reset();
        FAIL.with(|x| x.set(Some(failed)));
        let f = facts(Mode::Remote, true);
        let intent = State::new(true);
        let mut app = App::new(|s| {
            let enabled = s.read(&intent);
            s.declare(enabled.then(|| desired::<Mock>(&f)))
        });
        let error = app.settle(32).unwrap_err();
        assert!(error.to_string().contains("injected"), "{failed:?}: {error}");
        let startup = trace();
        assert!(!startup.contains(&Event::Mount(failed)));
        assert_eq!(app.runtime().mounted_len(), startup.len());
        assert_eq!(app.shutdown()?, Status::Stable);
        assert_eq!(app.runtime().mounted_len(), 0);
        let retired = trace();
        assert_eq!(startup.len(), retired.len());
        for event in startup {
            if let Event::Mount(r) = event {
                assert_eq!(retired.iter().filter(|x| **x == Event::Retire(r)).count(), 1);
            }
        }
    }
    Ok(())
}

#[test]
fn readiness_and_retirement_pause_the_same_graph() -> HostResult<()> {
    reset();
    WAIT_READY.with(|x| x.set(true));
    let f = facts(Mode::Remote, true);
    let intent = State::new(true);
        let mut app = App::new(|s| {
            let enabled = s.read(&intent);
            s.declare(enabled.then(|| desired::<Mock>(&f)))
        });
    assert!(matches!(app.settle(32)?, Status::Pending(_)));
    let events = trace();
    assert!(events.contains(&Event::Mount(Epoch)));
    assert!(!events.contains(&Event::Mount(Source)));
    WAIT_READY.with(|x| x.set(false));
    assert_eq!(app.settle(32)?, Status::Stable);
    assert!(!trace().contains(&Event::Mount(Epoch)));
    WAIT_RETIRE.with(|x| x.set(true));
    intent.set(false);
    assert!(matches!(app.settle(32)?, Status::Pending(_)));
    let events = trace();
    assert!(events.contains(&Event::Retire(Audio)));
    assert!(events.contains(&Event::Pending(Sender)));
    assert!(!events.contains(&Event::Retire(Link)));
    assert!(!events.contains(&Event::Retire(Authorization)));
    WAIT_RETIRE.with(|x| x.set(false));
    assert_eq!(app.settle(32)?, Status::Stable);
    let events = trace();
    before(&events, Event::Retire(Sender), Event::Retire(Link));
    before(&events, Event::Retire(Link), Event::Retire(Authorization));
    app.shutdown()?;
    assert_eq!(app.runtime().mounted_len(), 0);
    Ok(())
}
#[test]
fn every_retirement_failure_preserves_uncertified_hosts_and_retries_once() -> HostResult<()> {
    for failed in ALL {
        reset();
        let f = Facts::new(Budget::for_profile(Profile::Product, 3600).unwrap(),
            Mode::Remote, Some(ProductionBackend::Software), &STOP);
        let intent = State::new(true);
        let mut app = App::new(|s| {
            let enabled = s.read(&intent);
            s.declare(enabled.then(|| desired::<Mock>(&f)))
        });
        app.settle(32)?;
        assert_eq!(trace().len(), ALL.len());
        RETIRE_FAIL.with(|x| x.set(Some(failed)));
        intent.set(false);
        let first = app.settle(32);
        assert!(first.is_err(), "{failed:?}: {first:?}");
        assert!(app.shutdown().is_err());
        assert!(app.runtime().mounted_len() > 0);
        let mut retired = trace();
        assert!(!retired.contains(&Event::Retire(failed)));
        if failed == Sender {
            for held in [Link, Recorder, Source, Epoch, Authorization, Journal, Production, Peer] {
                assert!(!retired.contains(&Event::Retire(held)), "{held:?} retired before sender join");
            }
        }
        RETIRE_FAIL.with(|x| x.set(None));
        app.shutdown()?;
        retired.extend(trace());
        assert_eq!(app.runtime().mounted_len(), 0);
        for role in ALL {
            assert_eq!(retired.iter().filter(|e| **e == Event::Retire(role)).count(), 1,
                "{failed:?}: {role:?} retired more or less than once");
        }
    }
    Ok(())
}
