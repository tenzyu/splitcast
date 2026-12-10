use splitcast_zero_reactive::{Retained, Replacement, CommitError};

#[test]
fn retained_commit_never_retires_on_a_miss_and_releases_once() {
    let mut current = Retained::default();
    let mut retired = Vec::new();
    let mut retire = |v| { retired.push(v); Ok::<(), ()>(()) };
    current.reconcile(Replacement::Prepared(1), &mut retire).unwrap();
    for _ in 0..100 { current.reconcile(Replacement::Keep, &mut retire).unwrap(); }
    assert_eq!(current.current(), Some(&1));
    current.reconcile(Replacement::Prepared(2), &mut retire).unwrap();
    assert_eq!(current.current(), Some(&2));
    current.reconcile(Replacement::Absent, &mut retire).unwrap();
    current.reconcile(Replacement::Absent, &mut retire).unwrap();
    assert_eq!(retired, [1, 2]);
    assert!(current.current().is_none());
}

#[test]
fn uncertain_retirement_discards_candidate_and_latches_failure() {
    let mut current = Retained::default();
    current.reconcile(Replacement::Prepared(1), |_| Ok::<(),u32>(())).unwrap();
    let mut retired = Vec::new();
    let mut retire = |v| { retired.push(v); Err(v) };
    assert_eq!(current.reconcile(Replacement::Prepared(2), &mut retire),
        Err(CommitError::Retirement { previous: 1, candidate: Some(2) }));
    assert!(current.faulted());
    assert!(current.current().is_none());
    assert_eq!(current.reconcile(Replacement::Prepared(3), &mut retire), Err(CommitError::Faulted(Some(3))));
    assert_eq!(current.reconcile(Replacement::Absent, &mut retire), Err(CommitError::Faulted(None)));
    assert_eq!(retired, [1, 2, 3]);
}

#[test]
fn exhaustive_short_commit_sequences() {
    for mut sequence in 0..3usize.pow(7) {
        let mut slot = Retained::default();
        let mut expected = None;
        let mut retired = Vec::new();
        let mut expected_retired = Vec::new();
        for generation in 1..=7 {
            let desired = match sequence % 3 {
                0 => Replacement::Keep,
                1 => {
                    expected_retired.extend(expected.take());
                    Replacement::Absent
                }
                _ => {
                    expected_retired.extend(expected.replace(generation));
                    Replacement::Prepared(generation)
                }
            };
            sequence /= 3;
            slot.reconcile(desired, |v| { retired.push(v); Ok::<(), ()>(()) }).unwrap();
            assert_eq!(slot.current().copied(), expected);
            assert_eq!(retired, expected_retired);
        }
    }
}
