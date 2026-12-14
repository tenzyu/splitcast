//! Stable topology, one independent state per child, one changed leaf.
//! Visits count calls made by the root. They exclude internal registry scans.
//! Measure total steady-state edit cost separately, including any such scans.
mod meter;

use splitcast_zero_reactive::*;
use std::{cell::Cell, hint::black_box, time::Instant};

#[derive(Default, Clone, Copy)]
struct Counts {
    visits: usize,
    renders: usize,
    mounts: usize,
    updates: usize,
    retires: usize,
    last: (usize, usize),
}

thread_local! {
    static COUNTS: Cell<Counts> = Cell::default();
}

fn count(edit: impl FnOnce(&mut Counts)) {
    COUNTS.with(|cell| {
        let mut c = cell.get();
        edit(&mut c);
        cell.set(c);
    });
}

struct Host(usize);
impl Resource for Host {
    type Props = (usize, usize);
    type Inputs = ();

    fn mount(&(id, _): &Self::Props, _: &(), _: &Access<'_>) -> Result<Self> {
        count(|c| c.mounts += 1);
        Ok(Self(id))
    }

    const UPDATE: Option<Update<Self>> = Some(Update {
        accepts: |a, b| a.0 == b.0,
        apply: |this, props, _, _| {
            assert_eq!(this.0, props.0);
            count(|c| {
                c.updates += 1;
                c.last = *props;
            });
            Ok(())
        },
    });

    fn retire(&mut self, _: &Self::Props, _: &(), _: &Access<'_>) -> Result<Retirement> {
        count(|c| c.retires += 1);
        Ok(Retirement::Ready)
    }
}

struct Leaf;
impl Component for Leaf {
    type Props = (usize, State<usize>);
    type Output = ();

    fn render(scope: &mut Scope<'_>, (id, input): Self::Props) -> Result<()> {
        count(|c| c.renders += 1);
        let value = scope.read(&input);
        scope.resource::<Host>("host", (id, value), ())?;
        Ok(())
    }
}

fn measure(size: usize) -> Result<()> {
    let leaves: Vec<_> = (0..size).map(|i| (i.to_string(), State::new(0))).collect();
    let mut app = App::new(|scope| {
        for (id, (key, input)) in leaves.iter().enumerate() {
            count(|c| c.visits += 1);
            scope.component::<Leaf>(key, (id, input.clone()))?;
        }
        Ok(())
    });
    COUNTS.with(Cell::take);
    assert_eq!(app.flush()?, Status::Stable);
    assert_eq!(COUNTS.with(Cell::get).mounts, size);
    let target = &leaves[size - 1].1;
    let batch = (4096 / size).max(1);
    let mut samples = Vec::with_capacity(7);
    let mut totals = Counts::default();
    for round in 0..8 {
        COUNTS.with(Cell::take);
        let (calls, bytes) = meter::counters();
        let start = Instant::now();
        for i in 1..=batch {
            assert_eq!(
                app.set(target, black_box(round * batch + i))?,
                Status::Stable
            );
        }
        let elapsed = start.elapsed().as_nanos();
        let (end_calls, end_bytes) = meter::counters();
        let c = COUNTS.with(Cell::take);
        assert_eq!(
            (c.mounts, c.renders, c.updates, c.retires),
            (0, batch, batch, 0)
        );
        assert_eq!(c.last, (size - 1, (round + 1) * batch));
        if round != 0 {
            totals.visits += c.visits;
            totals.renders += c.renders;
            totals.mounts += c.mounts;
            totals.updates += c.updates;
            totals.retires += c.retires;
            samples.push((elapsed, end_calls - calls, end_bytes - bytes));
        }
    }
    assert_eq!(app.shutdown()?, Status::Stable);
    assert!(app.runtime().retirement_certified());
    assert_eq!(COUNTS.with(Cell::get).retires, size);

    samples.sort_unstable();
    let ns = |i: usize| samples[i].0 / batch as u128;
    let mut calls = samples.iter().map(|s| s.1).collect::<Vec<_>>();
    let mut bytes = samples.iter().map(|s| s.2).collect::<Vec<_>>();
    calls.sort_unstable();
    bytes.sort_unstable();
    let edits = batch * samples.len();
    let visits = totals.visits as f64 / edits as f64;
    print!(
        "{size}\t{batch}\t{visits:.2}\t{}\t{}\t{}\t{}\t",
        totals.renders / edits,
        totals.mounts / edits,
        totals.updates / edits,
        totals.retires / edits,
    );
    if cfg!(count_alloc) {
        let allocs = calls[3] as f64 / batch as f64;
        let requested = bytes[3] as f64 / batch as f64;
        println!("-\t-\t-\t{allocs:.2}\t{requested:.2}");
    } else {
        println!("{}\t{}\t{}\t-\t-", ns(0), ns(3), ns(6));
    }
    Ok(())
}

fn main() -> Result<()> {
    for size in [16, 256, 4096, 65536] {
        measure(size)?;
    }
    Ok(())
}
