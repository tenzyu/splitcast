use splitcast_zero_reactive::*;
use std::{cell::Cell, time::Instant};

thread_local! {
    static DROPS: Cell<usize> = const { Cell::new(0) };
}

struct Node;
impl Resource for Node {
    type Props = ();
    type Inputs = Option<Ref<Self>>;
    fn mount(_: &(), _: &Self::Inputs, _: &Access<'_>) -> Result<Self> {
        Ok(Node)
    }
    fn retire(&mut self, _: &(), _: &Self::Inputs, _: &Access<'_>) -> Result<Retirement> {
        DROPS.with(|d| d.set(d.get() + 1));
        Ok(Retirement::Ready)
    }
}

fn main() -> Result<()> {
    for size in [16, 64, 128] {
        for shape in ["chain", "star", "ordered"] {
            let mut samples = vec![];
            for _ in 0..11 {
                let mut app = App::new(|s| {
                    let root = s.resource::<Node>("root", (), None)?;
                    let mut last = root.clone();
                    for i in 1..size {
                        let next = s.resource::<Node>(
                            &i.to_string(),
                            (),
                            Some(if shape == "chain" {
                                last.clone()
                            } else {
                                root.clone()
                            }),
                        )?;
                        if shape == "ordered" && i > 1 {
                            s.require_retired(&last, &next)?;
                        }
                        last = next;
                    }
                    Ok(())
                });
                assert_eq!(app.flush()?, Status::Stable);
                DROPS.with(|d| d.set(0));
                let start = Instant::now();
                let status = app.shutdown()?;
                samples.push(start.elapsed().as_nanos());
                assert_eq!(status, Status::Stable);
                assert_eq!(DROPS.with(Cell::get), size);
                assert!(app.runtime().retirement_certified());
            }
            samples.sort();
            println!("{size}\t{shape}\t{}", samples[5]);
        }
    }
    Ok(())
}
