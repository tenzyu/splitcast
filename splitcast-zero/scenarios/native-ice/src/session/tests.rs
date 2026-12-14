mod epoch_fixture;
use super::desired::desired;
use super::*;
use splitcast_zero_flestr::components::{
    JournalSpec, LinkSpec, PipelineHosts, SourceInputs, SenderSpec, StreamSpec, SenderPorts, SenderInputs, StreamInputs, DrivePorts,
};
use splitcast_zero_reactive::Result as HostResult;
use splitcast_zero_reactive::{
    Access, App, Consume, Error, Readiness, Ref, Resource, Retirement, State, Status, Task, AffineResource, Transfer,
};
use splitcast_zero_transport::components::RecorderSpec;
use std::cell::{Cell, RefCell};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Run,
    Journal,
    Peer,
    Setup,
    Display,
    Authorization,
    Epoch,
    Serial,
    Pool,
    Source,
    Link,
    Recorder,
    Production,
    Sender,
    Audio,
    Stream,
}
use Role::*;
const ALL: [Role; 16] = [
    Run,
    Journal,
    Peer,
    Setup,
    Display,
    Authorization,
    Epoch,
    Serial,
    Pool,
    Source,
    Link,
    Recorder,
    Production,
    Sender,
    Audio,
    Stream,
];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Mount(Role),
    Retire(Role),
    Pending(Role),
}
thread_local! {
    static TRACE: RefCell<Vec<Event>> = const { RefCell::new(vec![]) };
    static FAIL: Cell<Option<Role>> = const { Cell::new(None) };
    static RETIRE_FAIL: Cell<Option<Role>> = const { Cell::new(None) };
    static WAIT_READY: Cell<bool> = const { Cell::new(false) };
    static WAIT_RETIRE: Cell<bool> = const { Cell::new(false) };
}
static STOP: AtomicBool = AtomicBool::new(false);
fn note(e: Event) {
    TRACE.with(|t| t.borrow_mut().push(e));
}
fn trace() -> Vec<Event> {
    TRACE.with(|t| std::mem::take(&mut *t.borrow_mut()))
}
fn reset() {
    trace();
    FAIL.with(|x| x.set(None));
    RETIRE_FAIL.with(|x| x.set(None));
    WAIT_READY.with(|x| x.set(false));
    WAIT_RETIRE.with(|x| x.set(false));
}
macro_rules! probe {
    ($name:ident, $role:ident, $props:ty, $inputs:ty) => {
        struct $name;
        impl Resource for $name {
            type Props = $props;
            type Inputs = $inputs;
            fn mount(_: &Self::Props, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Self> {
                if FAIL.with(|f| f.get()) == Some($role) {
                    return Err(Error::rejected(format!("injected {:?}", $role)));
                }
                note(Event::Mount($role));
                Ok(Self)
            }
            fn ready(
                &mut self,
                _: &Self::Props,
                _: &Self::Inputs,
                _: &Access<'_>,
            ) -> HostResult<Readiness> {
                if $role == Epoch && WAIT_READY.with(Cell::get) {
                    note(Event::Pending($role));
                    Ok(Readiness::Pending)
                } else {
                    Ok(Readiness::Ready)
                }
            }
            fn retire(
                &mut self,
                _: &Self::Props,
                _: &Self::Inputs,
                _: &Access<'_>,
            ) -> HostResult<Retirement> {
                if RETIRE_FAIL.with(Cell::get) == Some($role) {
                    return Err(Error::new(format!("injected retirement {:?}", $role)));
                }
                if $role == Sender && WAIT_RETIRE.with(Cell::get) {
                    note(Event::Pending($role));
                    return Ok(Retirement::Pending);
                }
                note(Event::Retire($role));
                Ok(Retirement::Ready)
            }
        }
    };
}
probe!(U, Run, Report, ());
probe!(J, Journal, JournalSpec, Ref<U>);
probe!(P, Peer, EvidencePeer, ());
probe!(X, Setup, (ProductionBackend, u64), Ref<P>);
probe!(D, Display, (), ());
probe!(C, Authorization, Revocation, Ref<U>);
probe!(E, Epoch, Stop, Ref<C>);
probe!(S, Serial, Stop, Ref<E>);
probe!(G, Pool, (), Ref<D>);
probe!(V, Source, (Profile, Report), SourceInputs<D, E, G>);
probe!(L, Link, LinkSpec, (Option<Ref<P>>, Ref<U>));
probe!(R, Recorder, RecorderSpec, (Ref<P>, Ref<U>));
probe!(O, Production, (u64, Report), (Ref<P>, Ref<U>, Ref<X>));
impl SenderPorts for T {
    type Drive = DrivePorts<V, E, J>;
    type Link = L;
    type Recorder = R;
}
probe!(T, Sender, SenderSpec, SenderInputs<T>);
probe!(A, Audio, Report, (Consume<T>, Ref<S>));
probe!(W, Stream, StreamSpec, StreamInputs<A, O, R, T>);
impl AffineResource for L {
    type Payload = ();
    fn transfer(&self) -> HostResult<&Transfer<()>> {
        Err(Error::new("trace-only mock has no payload"))
    }
}
impl AffineResource for T {
    type Payload = ();
    fn transfer(&self) -> HostResult<&Transfer<()>> {
        Err(Error::new("trace-only mock has no payload"))
    }
}
impl Task for W {
    type Output = ();
    fn run(&mut self, _: &StreamSpec, _: &Self::Inputs, a: &Access<'_>) -> HostResult<()> {
        a.check_dependencies()
    }
}
struct Mock;
impl PipelineHosts for Mock {
    type Run = U;
    type Journal = J;
    type Peer = P;
    type ObsSetup = X;
    type Display = D;
    type Authorization = C;
    type Epoch = E;
    type Serial = S;
    type Pool = G;
    type Source = V;
    type Link = L;
    type Recorder = R;
    type Production = O;
    type Sender = T;
    type Audio = A;
    type Stream = W;
}
fn facts(mode: Mode, production: bool) -> Request {
    Request::new(
        Config {
            budget: Budget::new(3).unwrap(),
            output: super::config::Output::new(mode, production.then_some(ProductionBackend::Software)).unwrap(),
        },
        Stop(&STOP),
    )
}
fn before(events: &[Event], a: Event, b: Event) {
    let x = events
        .iter()
        .position(|e| *e == a)
        .unwrap_or_else(|| panic!("missing {a:?}: {events:?}"));
    let y = events
        .iter()
        .position(|e| *e == b)
        .unwrap_or_else(|| panic!("missing {b:?}: {events:?}"));
    assert!(x < y, "{a:?} must precede {b:?}: {events:?}");
}
#[test]
fn same_operator_graph_completes_all_three_modes() -> HostResult<()> {
    for (profile, mode, production, count) in [Profile::Diagnostic, Profile::Product]
        .into_iter()
        .flat_map(|profile| {
            [
                (Mode::Loopback, false, 12),
                (Mode::Remote, false, 14),
                (Mode::Remote, true, 16),
            ]
            .into_iter()
            .map(move |(m, p, c)| (profile, m, p, c))
        })
    {
        reset();
        let f = Request::new(
            Config {
                budget: Budget::for_profile(profile, 3).unwrap(),
                output: super::config::Output::new(mode, production.then_some(ProductionBackend::Software)).unwrap(),
            },
            Stop(&STOP),
        );
        let intent = State::new(true);
        let mut app = App::new(|s| {
            let enabled = s.read(&intent);
            if enabled {
                desired::<Mock>(s, &f).map(Some)
            } else {
                Ok(None)
            }
        });
        assert_eq!(app.settle(32)?, Status::Stable);
        let stream = app.output().and_then(Option::as_ref).unwrap().clone();
        app.run_task(&stream)?;
        assert!(app.run_task(&stream).is_err());
        assert_eq!(app.runtime().mounted_len(), count);
        assert_eq!(
            app.render_count(),
            1,
            "startup needs only one desired evaluation"
        );
        let startup = trace();
        assert_eq!(startup.len(), count);
        before(&startup, Event::Mount(Run), Event::Mount(Journal));
        before(&startup, Event::Mount(Journal), Event::Mount(Authorization));
        if mode == Mode::Remote {
            before(&startup, Event::Mount(Peer), Event::Mount(Display));
        } else {
            assert!(!startup.contains(&Event::Mount(Peer)));
        }
        if production {
            before(&startup, Event::Mount(Setup), Event::Mount(Display));
        }
        before(&startup, Event::Mount(Display), Event::Mount(Authorization));
        before(&startup, Event::Mount(Authorization), Event::Mount(Epoch));
        before(&startup, Event::Mount(Epoch), Event::Mount(Serial));
        before(&startup, Event::Mount(Serial), Event::Mount(Pool));
        before(&startup, Event::Mount(Pool), Event::Mount(Source));
        before(&startup, Event::Mount(Source), Event::Mount(Link));
        before(&startup, Event::Mount(Link), Event::Mount(Sender));
        before(&startup, Event::Mount(Sender), Event::Mount(Audio));
        before(&startup, Event::Mount(Audio), Event::Mount(Stream));
        if mode == Mode::Remote {
            before(&startup, Event::Mount(Link), Event::Mount(Recorder));
            before(&startup, Event::Mount(Recorder), Event::Mount(Sender));
        }
        if production {
            before(&startup, Event::Mount(Recorder), Event::Mount(Production));
            before(&startup, Event::Mount(Production), Event::Mount(Sender));
        }
        app.settle(32)?;
        assert!(
            trace().is_empty(),
            "identical desired state must retain everything"
        );
        intent.set(false);
        assert_eq!(app.settle(32)?, Status::Stable);
        assert_eq!(
            app.runtime().mounted_len(),
            0,
            "empty desired state retires the entire session"
        );
        assert_eq!(
            app.render_count(),
            2,
            "shutdown needs only one additional desired evaluation"
        );
        app.shutdown()?;
        assert_eq!(app.runtime().mounted_len(), 0);
        let retirement = trace();
        assert_eq!(retirement.len(), count);
        before(&retirement, Event::Retire(Stream), Event::Retire(Audio));
        before(&retirement, Event::Retire(Audio), Event::Retire(Sender));
        before(&retirement, Event::Retire(Sender), Event::Retire(Link));
        before(&retirement, Event::Retire(Link), Event::Retire(Source));
        before(
            &retirement,
            Event::Retire(Source),
            Event::Retire(Authorization),
        );
        before(
            &retirement,
            Event::Retire(Authorization),
            Event::Retire(Journal),
        );
        before(&retirement, Event::Retire(Journal), Event::Retire(Run));
        if mode == Mode::Remote {
            // Peer configuration and run identity do not borrow one another.
            // Their actual receiver/recorder users must retire first.
            before(&retirement, Event::Retire(Link), Event::Retire(Peer));
            before(&retirement, Event::Retire(Recorder), Event::Retire(Peer));
            before(&retirement, Event::Retire(Recorder), Event::Retire(Run));
        }
        before(&retirement, Event::Retire(Source), Event::Retire(Pool));
        before(&retirement, Event::Retire(Pool), Event::Retire(Display));
        before(&retirement, Event::Retire(Audio), Event::Retire(Serial));
        if production {
            before(&retirement, Event::Retire(Production), Event::Retire(Setup));
        }
        if mode == Mode::Remote {
            before(&retirement, Event::Retire(Link), Event::Retire(Recorder));
            before(&retirement, Event::Retire(Recorder), Event::Retire(Source));
        }
        if production {
            before(
                &retirement,
                Event::Retire(Journal),
                Event::Retire(Production),
            );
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
            if enabled {
                desired::<Mock>(s, &f).map(Some)
            } else {
                Ok(None)
            }
        });
        let error = app.settle(32).unwrap_err();
        assert!(
            error.to_string().contains("injected"),
            "{failed:?}: {error}"
        );
        let startup = trace();
        assert!(!startup.contains(&Event::Mount(failed)));
        if failed == Link {
            assert!(!startup.contains(&Event::Mount(Recorder)));
        }
        if matches!(failed, Link | Recorder) {
            assert!(!startup.contains(&Event::Mount(Sender)));
        }
        assert_eq!(app.runtime().mounted_len(), startup.len());
        assert_eq!(app.shutdown()?, Status::Stable);
        assert_eq!(app.runtime().mounted_len(), 0);
        let retired = trace();
        assert_eq!(startup.len(), retired.len());
        for event in startup {
            if let Event::Mount(r) = event {
                assert_eq!(
                    retired.iter().filter(|x| **x == Event::Retire(r)).count(),
                    1
                );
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
        if enabled {
            desired::<Mock>(s, &f).map(Some)
        } else {
            Ok(None)
        }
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
        let f = Request::new(
            Config {
                budget: Budget::for_profile(Profile::Product, 3600).unwrap(),
                output: super::config::Output::Remote(Some(ProductionBackend::Software)),
            },
            Stop(&STOP),
        );
        let intent = State::new(true);
        let mut app = App::new(|s| {
            let enabled = s.read(&intent);
            if enabled {
                desired::<Mock>(s, &f).map(Some)
            } else {
                Ok(None)
            }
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
        if failed == Link {
            assert!(!retired.contains(&Event::Retire(Recorder)), "recorder sealed without receiver completion");
            assert!(!retired.contains(&Event::Retire(Source)));
        }
        if failed == Sender {
            for held in [
                Link,
                Recorder,
                Source,
                Epoch,
                Authorization,
                Journal,
                Production,
                Peer,
            ] {
                assert!(
                    !retired.contains(&Event::Retire(held)),
                    "{held:?} retired before sender join"
                );
            }
        }
        if failed == Authorization {
            // Authorization failure protects the run and its required
            // receipts, not a GPU device with no remaining GPU readers.
            for independent in [Display, Pool, Serial] {
                assert!(
                    retired.contains(&Event::Retire(independent)),
                    "{independent:?} blocked by unrelated authorization"
                );
            }
        }
        RETIRE_FAIL.with(|x| x.set(None));
        app.shutdown()?;
        retired.extend(trace());
        assert_eq!(app.runtime().mounted_len(), 0);
        for role in ALL {
            assert_eq!(
                retired
                    .iter()
                    .filter(|e| **e == Event::Retire(role))
                    .count(),
                1,
                "{failed:?}: {role:?} retired more or less than once"
            );
        }
    }
    Ok(())
}

#[test]
fn local_obs_uses_only_the_common_capture_graph() -> HostResult<()> {
    for failed in [None, Some(Run), Some(Authorization), Some(Epoch)] {
        reset();
        FAIL.with(|f| f.set(failed));
        let f = facts(Mode::Remote, false);
        let mut app = App::new(|s| {
            super::local::desired::<Mock>(s, &f.report, &f.revocation, 3, Stop(&STOP))
        });
        let result = app.settle(32);
        assert_eq!(result.is_err(), failed.is_some());
        let startup = trace();
        if failed.is_none() {
            assert_eq!(app.runtime().mounted_len(), 4);
            assert_eq!(
                startup,
                [
                    Event::Mount(Run),
                    Event::Mount(Authorization),
                    Event::Mount(Epoch)
                ]
            );
        }
        app.shutdown()?;
        let retired = trace();
        assert_eq!(app.runtime().mounted_len(), 0);
        let expected: Vec<_> = startup
            .into_iter()
            .rev()
            .map(|event| match event {
                Event::Mount(role) => Event::Retire(role),
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(retired, expected);
    }
    Ok(())
}

#[test]
fn foreground_admits_only_after_success_and_retires_every_acquisition() {
    for failure in std::iter::once(None).chain(ALL.into_iter().map(Some)) {
        reset();
        FAIL.with(|f| f.set(failure));
        let (request, permit) = Request::prepare(facts(Mode::Remote, true).config, Stop(&STOP));
        let mut ready = false;
        let (result, retired) = foreground(
            &request.report,
            permit,
            &request.revocation,
            |scope| desired::<Mock>(scope, &request),
            || {
                assert!(!request.report.closing().draining());
                ready = true;
            },
        );
        assert_eq!(ready, failure.is_none());
        assert_eq!(result.is_ok(), ready);
        assert_eq!(request.report.closing().draining(), ready);
        assert!(retired, "{failure:?}");
        let events = trace();
        for role in ALL {
            let count = |event| events.iter().filter(|&&e| e == event).count();
            assert_eq!(count(Event::Mount(role)), count(Event::Retire(role)));
        }
    }
}
