use splitcast_zero_reactive::*;
use std::cell::Cell;

thread_local! {
    static EXECUTIONS: Cell<u32> = const { Cell::new(0) };
    static DRIFT: Cell<bool> = const { Cell::new(false) };
    static READY: Cell<bool> = const { Cell::new(true) };
    static RETIRED: Cell<u32> = const { Cell::new(0) };
}
struct Device;
impl Resource for Device {
    type Props = u32;
    type Inputs = ();
    fn mount(_: &u32, _: &(), _: &Access<'_>) -> Result<Self> { Ok(Self) }
    fn ready(&mut self, _: &u32, _: &(), _: &Access<'_>) -> Result<Readiness> {
        Ok(if READY.with(Cell::get) { Readiness::Ready } else { Readiness::Pending })
    }
    fn observe(&self, _: &u32, _: &(), _: &Access<'_>) -> Result<Health> {
        Ok(if DRIFT.with(Cell::get) { Health::Replace } else { Health::Current })
    }
    fn retire(&mut self, _: &u32, _: &(), _: &Access<'_>) -> Result<Retirement> {
        RETIRED.with(|n| n.set(n.get()+1));
        Ok(Retirement::Ready)
    }
}
const DEVICE: Slot<Device> = Slot::new("device");
const JOB: Slot<Job> = Slot::new("job");

struct Job;
impl Resource for Job {
    type Props = bool;
    type Inputs = Ref<Device>;
    fn mount(_: &bool, _: &Self::Inputs, _: &Access<'_>) -> Result<Self> { Ok(Self) }
    fn retire(&mut self, _: &bool, input: &Self::Inputs, a: &Access<'_>) -> Result<Retirement> {
        // The runtime supplies the exact declaration; Job does not duplicate it.
        a.get(input)?;
        Ok(Retirement::Ready)
    }
}
impl Task for Job {
    type Output = u32;
    fn run(&mut self, panic: &bool, input: &Self::Inputs, a: &Access<'_>) -> Result<u32> {
        a.get(input)?;
        a.check_dependencies()?;
        let n = EXECUTIONS.with(|n| { n.set(n.get()+1); n.get() });
        assert!(!panic, "injected task panic");
        Ok(n)
    }
}
#[test]
fn task_is_scoped_to_stable_generation_and_runs_at_most_once() -> Result<()> {
    let state = State::new(1u32);
    let mut app = App::new(|s| {
        let value = s.read(&state);
        s.declare((JOB.with(&false, DEVICE), DEVICE.with(&value, ())))
    });
    assert!(app.run_slot(JOB).is_err());
    READY.with(|r| r.set(false));
    assert!(matches!(app.flush()?, Status::Pending(_)));
    assert!(app.run_slot(JOB).is_err());
    READY.with(|r| r.set(true));
    app.flush()?;
    assert_eq!(app.run_slot(JOB)?,1);
    assert!(app.run_slot(JOB).is_err());
    state.set(2);
    assert!(app.run_slot(JOB).is_err(), "uncommitted desired state");
    app.flush()?;
    assert_eq!(app.run_slot(JOB)?,2);
    app.shutdown()?;
    assert_eq!(RETIRED.with(Cell::get),2);
    Ok(())
}
#[test]
fn drift_during_task_faults_without_recreating_live_dependencies() -> Result<()> {
    let mut app = App::new(|s| s.declare((DEVICE.with(&1, ()), JOB.with(&false, DEVICE))));
    app.flush()?;
    DRIFT.with(|d| d.set(true));
    assert!(app.run_slot(JOB).unwrap_err().to_string().contains("changed during task"));
    assert_eq!(app.runtime().mounted_len(),2);
    assert_eq!(EXECUTIONS.with(Cell::get),0);
    assert!(app.runtime().fault().is_some());
    app.shutdown()?;
    assert_eq!(RETIRED.with(Cell::get),1);
    Ok(())
}
#[test]
fn task_panic_retains_dependency_graph_for_cleanup() -> Result<()> {
    let mut app = App::new(|s| s.declare((DEVICE.with(&1, ()), JOB.with(&true, DEVICE))));
    app.flush()?;
    assert!(app.run_slot(JOB).unwrap_err().to_string().contains("panicked"));
    assert_eq!(app.runtime().mounted_len(),2);
    assert!(app.run_slot(JOB).is_err());
    app.shutdown()?;
    assert_eq!(RETIRED.with(Cell::get),1);
    Ok(())
}
struct Mutable;
impl Resource for Mutable {
    type Props = u32;
    type Inputs = ();
    fn mount(_: &u32, _: &(), _: &Access<'_>) -> Result<Self> { Ok(Self) }
    fn change(_: &u32, _: &u32) -> Change { Change::Update }
    fn update(&mut self, _: &u32, _: &(), _: &Access<'_>) -> Result<()> { Ok(()) }
    fn retire(&mut self, props: &u32, _: &(), _: &Access<'_>) -> Result<Retirement> {
        assert_eq!(*props, 7, "retire receives the committed updated props");
        Ok(Retirement::Ready)
    }
}
#[test]
fn lifecycle_uses_committed_updated_props_without_host_copy() -> Result<()> {
    let state = State::new(1u32);
    let mut app = App::new(|s| {
        let p = s.read(&state);
        s.declare(Slot::<Mutable>::new("mutable").with(&p, ()))
    });
    app.flush()?;
    app.set(&state, 7)?;
    app.shutdown()?;
    Ok(())
}
