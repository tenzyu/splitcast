use splitcast_zero_reactive::*;
use std::{cell::Cell, time::Duration};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Behavior {
    Reject,
    Slow,
    External,
    FailedRetire,
}

thread_local! {
    static TICKET: Cell<Option<Operation>> = const { Cell::new(None) };
    static RELEASES: Cell<u32> = const { Cell::new(0) };
}

#[derive(Default)]
struct Host {
    probes: u32,
    drains: u32,
}

impl Resource for Host {
    type Props = Behavior;
    type Inputs = ();

    fn mount(behavior: &Behavior, _: &(), _: &Access<'_>) -> Result<Self> {
        if *behavior == Behavior::Reject {
            return Err(Error::rejected("mount rejected"));
        }
        Ok(Self::default())
    }

    fn ready(&mut self, behavior: &Behavior, _: &(), access: &Access<'_>) -> Result<Readiness> {
        self.probes += 1;
        Ok(match behavior {
            Behavior::Slow if self.probes < 3 => Readiness::Pending,
            Behavior::External => {
                assert_eq!(self.probes, 1);
                TICKET.with(|ticket| ticket.set(access.operation()));
                Readiness::Awaiting
            }
            _ => Readiness::Ready,
        })
    }

    fn retire(&mut self, behavior: &Behavior, _: &(), _: &Access<'_>) -> Result<Retirement> {
        self.drains += 1;
        match behavior {
            Behavior::FailedRetire => {
                RELEASES.with(|count| count.set(count.get() + 1));
                Err(Error::new("release unconfirmed"))
            }
            Behavior::Slow if self.drains < 3 => Ok(Retirement::Pending),
            _ => Ok(Retirement::Ready),
        }
    }
}

#[test]
fn failure_does_not_erase_progress_or_consume_the_poll_budget() -> Result<()> {
    let mut app = App::new(|s| {
        s.resource::<Host>("a", Behavior::Reject, ())?;
        s.resource::<Host>("b", Behavior::Slow, ())
    });
    let pending = app.drive(Duration::ZERO, 1)?;
    assert!(matches!(pending.progress, Progress::Poll(_)));
    assert_eq!(pending.faults.len(), 1);
    assert!(app.get(app.output().unwrap()).is_err());
    let complete = app.step()?;
    assert_eq!(complete.progress, Progress::Idle);
    assert_eq!(complete.faults.len(), 1);
    assert!(complete.require_stable().is_err());
    assert_eq!(app.get(app.output().unwrap())?.probes, 3);
    app.close(Duration::ZERO, 2)?.require_stable()
}

#[test]
fn external_evidence_yields_after_pollable_siblings_finish() -> Result<()> {
    let mut app = App::new(|s| {
        s.resource::<Host>("a", Behavior::External, ())?;
        s.resource::<Host>("b", Behavior::Slow, ())
    });
    let pending = app.drive(Duration::ZERO, 10)?;
    assert!(matches!(pending.progress, Progress::Awaiting(_)));
    assert_eq!(app.commit_count(), 3);
    assert_eq!(app.get(app.output().unwrap())?.probes, 3);
    let ticket = TICKET.with(Cell::take).unwrap();
    assert!(app.complete(ticket.complete(Ok(())))?);
    app.step()?.require_stable()?;
    app.close(Duration::ZERO, 2)?.require_stable()
}

#[test]
fn automatic_drain_never_retries_an_uncertain_release() -> Result<()> {
    let mut app = App::new(|s| {
        s.resource::<Host>("a", Behavior::FailedRetire, ())?;
        s.resource::<Host>("b", Behavior::Slow, ())
    });
    app.drive(Duration::ZERO, 2)?.require_stable()?;
    let outcome = app.close(Duration::ZERO, 10)?;
    assert!(matches!(outcome.progress, Progress::Blocked(_)));
    assert_eq!(outcome.faults.len(), 1);
    assert_eq!(app.runtime().mounted_len(), 1);
    assert!(!app.runtime().retirement_certified());
    assert_eq!(RELEASES.with(Cell::get), 1);
    Ok(())
}

#[test]
fn invalid_declaration_is_a_step_error() {
    let mut app = App::new(|s| {
        s.resource::<Host>("a", Behavior::Slow, ())?;
        s.resource::<Host>("a", Behavior::Slow, ())
    });
    assert!(app.step().is_err());
    assert_eq!(app.runtime().mounted_len(), 0);
}

#[test]
fn callback_invalidation_cannot_be_masked_by_an_external_wait() -> Result<()> {
    struct Invalidates;
    impl Resource for Invalidates {
        type Props = State<bool>;
        type Inputs = ();
        fn mount(_: &State<bool>, _: &(), _: &Access<'_>) -> Result<Self> {
            Ok(Self)
        }
        fn ready(&mut self, state: &State<bool>, _: &(), access: &Access<'_>) -> Result<Readiness> {
            TICKET.with(|ticket| ticket.set(access.operation()));
            state.set(false);
            Ok(Readiness::Awaiting)
        }
        fn retire(&mut self, _: &State<bool>, _: &(), _: &Access<'_>) -> Result<Retirement> {
            Ok(Retirement::Ready)
        }
    }
    let desired = State::new(true);
    let mut app = App::new(|s| {
        if s.read(&desired) {
            s.resource::<Invalidates>("resource", desired.clone(), ())?;
        }
        Ok(())
    });
    assert_eq!(app.step()?.progress, Progress::Recompute);
    assert!(matches!(app.step()?.progress, Progress::Awaiting(_)));
    let ticket = TICKET.with(Cell::take).unwrap();
    assert!(app.complete(ticket.complete(Ok(())))?);
    app.step()?.require_stable()?;
    assert!(app.runtime().retirement_certified());
    Ok(())
}
