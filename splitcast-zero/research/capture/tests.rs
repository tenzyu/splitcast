#[path = "acquisition.rs"]
mod acquisition;

#[test]
fn counters_start_empty() {
    let clock = acquisition::Clock::new(60);
    assert_eq!((clock.requests, clock.ready, clock.failed), (0, 0, 0));
}
