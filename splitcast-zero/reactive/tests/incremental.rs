//! A declaration comparison is allowed. A second comparison against the
//! physical owner of an unrelated branch indicates a full reconciliation.
use splitcast_zero_reactive::*;
use std::cell::Cell;

thread_local! {
    static COMPARISONS: Cell<usize> = const { Cell::new(0) };
}

#[derive(Clone, Eq)]
struct Fixed;
impl PartialEq for Fixed {
    fn eq(&self, _: &Self) -> bool {
        COMPARISONS.with(|c| c.set(c.get() + 1));
        true
    }
}
struct Primary;
impl Resource for Primary {
    type Props = Fixed;
    type Inputs = ();
    fn mount(_: &Fixed, _: &(), _: &Access<'_>) -> Result<Self> {
        Ok(Self)
    }
    fn retire(&mut self, _: &Fixed, _: &(), _: &Access<'_>) -> Result<Retirement> {
        Ok(Retirement::Ready)
    }
}

struct Extra;
impl Resource for Extra {
    type Props = u32;
    type Inputs = Watch<Primary>;
    fn mount(_: &u32, _: &Self::Inputs, _: &Access<'_>) -> Result<Self> {
        Ok(Self)
    }
    fn retire(&mut self, _: &u32, _: &Self::Inputs, _: &Access<'_>) -> Result<Retirement> {
        Ok(Retirement::Ready)
    }
}

#[test]
fn unrelated_physical_declarations_are_never_rediffed() -> Result<()> {
    let extra = State::new(None);
    let mut app = App::new(|s| {
        let source = s.resource::<Primary>("source", Fixed, ())?;
        for i in 0..63 {
            s.resource::<Primary>(&i.to_string(), Fixed, ())?;
        }
        if let Some(value) = s.read(&extra) {
            s.resource::<Extra>("extra", value, Watch::new(source.clone()))?;
        }
        Ok(source)
    });
    app.flush()?;
    let source = app.output().unwrap().clone();
    let before = app.runtime().stamp(&source)?;
    for value in [Some(1), Some(2), None, Some(3), None] {
        COMPARISONS.with(|c| c.set(0));
        assert_eq!(app.set(&extra, value)?, Status::Stable);
        assert_eq!(app.runtime().stamp(&source)?, before);
        assert_eq!(COMPARISONS.with(Cell::get), 64);
    }
    assert_eq!(app.validation_count(), 5);
    app.shutdown()?;
    Ok(())
}
