//! Independent fact-based oracle for the two-generation external-completion
//! subset of Generations.tla. It never imports the implementation's Phase,
//! Intent, graph, admission masks, or reconciliation functions.
use splitcast_zero_reactive::*;
use std::cell::{Cell, RefCell};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Evidence {
    #[default]
    None,
    Outstanding,
    Accepted,
    Failed,
}

#[derive(Clone, Copy, Debug, Default)]
struct Owner {
    acquired: bool,
    ready: Evidence,
    withdrawn: bool,
    retirement: Evidence,
}
impl Owner {
    fn alive(self) -> bool {
        self.acquired && self.retirement != Evidence::Accepted
    }
    fn failed(self) -> bool {
        self.ready == Evidence::Failed || self.retirement == Evidence::Failed
    }
}

struct Reference {
    mode: Handover,
    requested: bool,
    owners: [Owner; 2],
    publication: Option<u32>,
}
impl Reference {
    fn new(mode: Handover) -> Self {
        let mut result = Self {
            mode,
            requested: true,
            owners: [
                Owner {
                    acquired: true,
                    ready: Evidence::Accepted,
                    ..Owner::default()
                },
                Owner::default(),
            ],
            publication: Some(1),
        };
        result.saturate();
        result
    }

    // The oracle derives eligible actions directly from facts. It does not
    // mirror graph diffs, candidate indices, retirement ordering or fast paths.
    fn saturate(&mut self) {
        let [mut old, mut new] = self.owners;
        if self.requested && !new.acquired && (self.mode != Handover::Exclusive || !old.alive()) {
            new.acquired = true;
            new.ready = Evidence::Outstanding;
        }

        if !self.requested
            || self.mode == Handover::Exclusive
            || (self.mode == Handover::Retained
                && matches!(new.ready, Evidence::Accepted | Evidence::Failed))
        {
            old.withdrawn = true;
        }
        if !self.requested
            || (self.mode == Handover::Retained && old.retirement == Evidence::Failed)
        {
            new.withdrawn = true;
        }

        let new_can_publish = self.requested
            && new.alive()
            && new.ready == Evidence::Accepted
            && !new.withdrawn
            && (self.mode == Handover::Parallel || !old.alive());
        if new_can_publish {
            old.withdrawn = true;
        }
        self.publication = if new_can_publish {
            Some(2)
        } else if old.alive() && !old.withdrawn && !old.failed() {
            Some(1)
        } else {
            None
        };

        // Retained candidate's unknown preparation is a temporary hold
        // until certified candidate retirement; no implicit retry.
        let old_protected =
            self.mode == Handover::Retained && new.alive() && new.ready == Evidence::Failed;
        for (o, protected) in [(&mut old, old_protected), (&mut new, false)] {
            if o.alive()
                && o.withdrawn
                && !o.failed()
                && !protected
                && o.ready != Evidence::Outstanding
                && o.retirement == Evidence::None
            {
                o.retirement = Evidence::Outstanding;
            }
        }
        self.owners = [old, new];
    }

    fn deliver(&mut self, command: Command) -> bool {
        if command == Command::Cancel {
            self.requested = false;
            self.saturate();
            return false;
        }
        let (value, kind, success) = command.completion();
        let owner = &mut self.owners[(value - 1) as usize];
        let fact = match kind {
            OperationKind::Readiness => &mut owner.ready,
            OperationKind::Retirement => &mut owner.retirement,
        };
        let accepted = *fact == Evidence::Outstanding;
        if accepted {
            *fact = if success {
                Evidence::Accepted
            } else {
                Evidence::Failed
            };
        }
        self.saturate();
        accepted
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Command {
    Ready,
    ReadyFailed,
    OldReleased,
    OldReleaseFailed,
    Cancel,
    NewReleased,
    NewReleaseFailed,
}
const COMMANDS: [Command; 7] = [
    Command::Ready,
    Command::ReadyFailed,
    Command::OldReleased,
    Command::OldReleaseFailed,
    Command::Cancel,
    Command::NewReleased,
    Command::NewReleaseFailed,
];
impl Command {
    fn completion(self) -> (u32, OperationKind, bool) {
        use Command::*;
        match self {
            Ready => (2, OperationKind::Readiness, true),
            ReadyFailed => (2, OperationKind::Readiness, false),
            OldReleased => (1, OperationKind::Retirement, true),
            OldReleaseFailed => (1, OperationKind::Retirement, false),
            NewReleased => (2, OperationKind::Retirement, true),
            NewReleaseFailed => (2, OperationKind::Retirement, false),
            Cancel => unreachable!(),
        }
    }
}

thread_local! {
    static ISSUED: RefCell<Vec<(u32, Operation)>> = const { RefCell::new(vec![]) };
    static ACQUIRED: Cell<[u32;2]> = const { Cell::new([0,0]) };
    static RELEASED: Cell<[u32;2]> = const { Cell::new([0,0]) };
    static CLEANUP: Cell<bool> = const { Cell::new(false) };
}
fn record(c: &'static std::thread::LocalKey<Cell<[u32; 2]>>, value: u32) {
    c.with(|c| {
        let mut counts = c.get();
        counts[(value - 1) as usize] += 1;
        c.set(counts);
    });
}

struct Physical(u32);
impl Drop for Physical {
    fn drop(&mut self) {
        record(&RELEASED, self.0);
    }
}
impl Resource for Physical {
    type Props = (u32, Handover);
    type Inputs = ();
    fn mount(p: &Self::Props, _: &(), _: &Access<'_>) -> Result<Self> {
        record(&ACQUIRED, p.0);
        Ok(Self(p.0))
    }
    fn handover(_: &Self::Props, new: &Self::Props) -> Handover {
        new.1
    }
    fn ready(&mut self, _: &Self::Props, _: &(), a: &Access<'_>) -> Result<Readiness> {
        if self.0 == 1 {
            return Ok(Readiness::Ready);
        }
        ISSUED.with(|v| v.borrow_mut().push((self.0, a.operation().unwrap())));
        Ok(Readiness::Awaiting)
    }
    fn retire(&mut self, _: &Self::Props, _: &(), a: &Access<'_>) -> Result<Retirement> {
        if CLEANUP.with(Cell::get) {
            return Ok(Retirement::Ready);
        }
        ISSUED.with(|v| v.borrow_mut().push((self.0, a.operation().unwrap())));
        Ok(Retirement::Awaiting)
    }
}
struct Independent;
impl Resource for Independent {
    type Props = ();
    type Inputs = ();
    fn mount(_: &(), _: &(), _: &Access<'_>) -> Result<Self> {
        Ok(Self)
    }
    fn retire(&mut self, _: &(), _: &(), _: &Access<'_>) -> Result<Retirement> {
        Ok(Retirement::Ready)
    }
}

fn op(value: u32, kind: OperationKind) -> Option<Operation> {
    ISSUED.with(|v| {
        v.borrow()
            .iter()
            .find(|(g, t)| *g == value && t.kind() == kind)
            .map(|(_, t)| *t)
    })
}

#[test]
fn finite_external_completion_traces_refine_reference() -> Result<()> {
    // Every length-four word over success, failure, cancellation and
    // duplicate/out-of-order delivery, for each handover contract.
    for mode in [Handover::Exclusive, Handover::Retained, Handover::Parallel] {
        for mut word in 0..COMMANDS.len().pow(4) {
            let script = std::array::from_fn::<_, 4, _>(|_| {
                let c = COMMANDS[word % COMMANDS.len()];
                word /= COMMANDS.len();
                c
            });
            ISSUED.with(|x| x.borrow_mut().clear());
            ACQUIRED.with(|x| x.set([0, 0]));
            RELEASED.with(|x| x.set([0, 0]));
            CLEANUP.with(|x| x.set(false));

            let desired = State::new(1u32);
            let mut app = App::new(|s| {
                let v = s.read(&desired);
                let p = if v == 0 {
                    None
                } else {
                    Some(s.resource::<Physical>("p", (v, mode), ())?)
                };
                let z = s.resource::<Independent>("z", (), ())?;
                Ok((p, z))
            });
            app.flush()?;
            let p = app.output().unwrap().0.clone().unwrap();
            let z = app.output().unwrap().1.clone();
            app.set(&desired, 2)?;
            let mut reference = Reference::new(mode);

            let check = |app: &App<_, _>, reference: &Reference| {
                assert_eq!(
                    app.get(&p).ok().map(|p| p.0),
                    reference.publication,
                    "{mode:?} {script:?} publication"
                );
                assert!(app.get(&z).is_ok(), "{mode:?} {script:?} independent");
                assert_eq!(
                    app.runtime().mounted_len(),
                    1 + reference.owners.iter().filter(|o| o.alive()).count(),
                    "{mode:?} {script:?} owner count"
                );
                assert_eq!(
                    app.runtime().fault().is_some(),
                    reference.owners.iter().any(|o| o.failed()),
                    "{mode:?} {script:?} fault"
                );
                for (i, owner) in reference.owners.iter().enumerate() {
                    let value = (i + 1) as u32;
                    assert_eq!(
                        ACQUIRED.with(|c| c.get()[i]),
                        u32::from(owner.acquired),
                        "{mode:?} {script:?} acquire"
                    );
                    assert_eq!(
                        RELEASED.with(|c| c.get()[i]),
                        u32::from(owner.retirement == Evidence::Accepted),
                        "{mode:?} {script:?} release"
                    );
                    assert_eq!(
                        op(value, OperationKind::Retirement).is_some(),
                        owner.retirement != Evidence::None,
                        "{mode:?} {script:?} issue retirement"
                    );
                    if value == 2 {
                        assert_eq!(
                            op(value, OperationKind::Readiness).is_some(),
                            owner.ready != Evidence::None,
                            "{mode:?} {script:?} issue readiness"
                        );
                    }
                }
            };
            check(&app, &reference);
            for command in script {
                let expected = reference.deliver(command);
                if command == Command::Cancel {
                    let _ = app.set(&desired, 0);
                } else {
                    let (v, k, success) = command.completion();
                    let accepted = if let Some(ticket) = op(v, k) {
                        app.complete(ticket.complete(if success {
                            Ok(())
                        } else {
                            Err(Error::new("injected native uncertainty"))
                        }))?
                    } else {
                        false
                    };
                    assert_eq!(
                        accepted, expected,
                        "{mode:?} {script:?} {command:?} completion"
                    );
                }
                // Finite eager effects; external operations never complete
                // without an explicit event. Extra flush is idempotent.
                for _ in 0..3 {
                    let _ = app.flush();
                }
                check(&app, &reference);
            }
            // Only this test's mock can provide fresh certified cleanup after
            // uncertainty. Discharge outstanding tickets before explicit retry.
            CLEANUP.with(|x| x.set(true));
            let _ = app.set(&desired, 0);
            let issued = ISSUED.with(|v| v.borrow().clone());
            for (_, ticket) in issued {
                let _ = app.complete(ticket.complete(Ok(())))?;
            }
            for _ in 0..3 {
                let _ = app.shutdown();
            }
            assert!(
                app.runtime().retirement_certified(),
                "{mode:?} {script:?} mock cleanup"
            );
        }
    }
    Ok(())
}
