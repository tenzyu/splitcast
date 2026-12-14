//! Compare the indexed traversal with the same kernel over every owner.
//! The integration tests separately compare effects with an independent model.
use super::*;
use crate::{Access, Retirement, Update};

struct Host;
impl Resource for Host {
    type Props = bool;
    type Inputs = Option<Ref<Self>>;
    const UPDATE: Option<Update<Self>> = Some(Update {
        accepts: |_, _| true,
        apply: |_, _, _, _| Ok(()),
    });
    fn mount(_: &bool, parent: &Self::Inputs, a: &Access<'_>) -> Result<Self> {
        if let Some(parent) = parent {
            a.get(parent)?;
        }
        Ok(Self)
    }
    fn retire(&mut self, _: &bool, _: &Self::Inputs, _: &Access<'_>) -> Result<Retirement> {
        Ok(Retirement::Ready)
    }
}

fn trace(mut word: u32, full: bool) -> Result<Vec<Vec<(u64, u64)>>> {
    let state = State::new(0);
    let mut app = App::new(|s| {
        let bits = s.read(&state);
        let a = s.resource::<Host>("a", bits & 1 != 0, None)?;
        let z = s.resource::<Host>("z", bits & 2 != 0, None)?;
        let parent = if bits & 4 == 0 { &a } else { &z };
        let middle = s.resource::<Host>("m", false, Some(parent.clone()))?;
        let mut keys = vec![a, z, middle.clone()];
        if bits & 8 != 0 {
            keys.push(s.resource::<Host>("extra", false, Some(middle))?);
        }
        Ok(keys)
    });
    let mut history = Vec::new();
    for _ in 0..3 {
        state.set(word & 15);
        word >>= 4;
        // Disable the settled-snapshot shortcut without changing host state.
        app.pending = full;
        assert_eq!(app.flush()?, Status::Stable);
        let keys = app.output().unwrap();
        assert_eq!(app.runtime().mounted_len(), keys.len());
        let mut stamps = Vec::new();
        for key in keys {
            let stamp = app.runtime().stamp(key)?;
            stamps.push((stamp.generation(), stamp.revision()));
        }
        history.push(stamps);
    }
    assert_eq!(app.shutdown()?, Status::Stable);
    Ok(history)
}

#[test]
fn sparse_matches_full_for_rewires_updates_and_membership() -> Result<()> {
    for word in 0..16u32.pow(3) {
        assert_eq!(trace(word, false)?, trace(word, true)?, "{word:03x}");
    }
    Ok(())
}
