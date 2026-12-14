//! Cooperative control-plane progress. No thread, timer or executor is
//! installed. The caller may either integrate single steps or lend its
//! foreground thread for a bounded number of timed retries.
use crate::{App, Error, Key, Result, Scope, Status};
use std::time::Duration;

/// The next useful action, independent of failures on other branches.
/// Keys are diagnostic witnesses, not authority to complete an operation.
#[derive(Debug, PartialEq, Eq)]
pub enum Progress {
    Idle,
    Recompute,
    Poll(Key),
    Awaiting(Key),
    Blocked(Key),
}

#[must_use]
#[derive(Debug)]
pub struct Outcome {
    pub progress: Progress,
    pub faults: Vec<Error>,
}

impl Outcome {
    /// For products that require every declared resource to be ready.
    pub fn require_stable(self) -> Result<()> {
        if let Some(error) = self.faults.into_iter().next() {
            return Err(error);
        }
        match self.progress {
            Progress::Idle => Ok(()),
            Progress::Recompute => Err(Error::new("pending declaration changes")),
            Progress::Poll(key) => Err(Error::new(format!("poll budget exhausted: {key}"))),
            Progress::Awaiting(key) => {
                Err(Error::new(format!("awaiting external evidence: {key}")))
            }
            Progress::Blocked(key) => Err(Error::new(format!("progress blocked: {key}"))),
        }
    }
}

fn drive(
    mut step: impl FnMut() -> Result<Outcome>,
    interval: Duration,
    retries: usize,
) -> Result<Outcome> {
    let mut outcome = step()?;
    for _ in 0..retries {
        match outcome.progress {
            Progress::Poll(_) => std::thread::sleep(interval),
            Progress::Recompute => {}
            _ => break,
        }
        outcome = step()?;
    }
    Ok(outcome)
}

impl<O, F: Fn(&mut Scope<'_>) -> Result<O>> App<F, O> {
    /// Evaluate dirty declarations and advance native operations once.
    /// Invalid declarations and kernel errors abort the step. Resource
    /// failures coexist with progress in the returned snapshot.
    pub fn step(&mut self) -> Result<Outcome> {
        let status = self.settle_step(64)?;
        let mut outcome = self.runtime.outcome(status);
        // The same host callback can request external evidence and mutate
        // an observed input. That new intent must not wait for a ticket.
        if self.dirty() {
            outcome.progress = Progress::Recompute;
        }
        Ok(outcome)
    }

    pub(super) fn settle_step(&mut self, max_rounds: usize) -> Result<Status> {
        for _ in 0..max_rounds {
            let status = self.flush_step()?;
            if matches!(status, Status::Pending(_)) || !self.dirty() {
                return Ok(status);
            }
        }
        Err(Error::new(
            "reactive graph did not converge within commit budget",
        ))
    }

    /// One step plus at most `retries` timed polls. This bounds retries,
    /// not time spent inside a synchronous host callback.
    pub fn drive(&mut self, interval: Duration, retries: usize) -> Result<Outcome> {
        drive(|| self.step(), interval, retries)
    }

    /// Close admission and drive retirement. An external ticket yields
    /// immediately. Automatic polls cannot retry an uncertain release.
    pub fn close(&mut self, interval: Duration, retries: usize) -> Result<Outcome> {
        let mut explicit = !self.closed;
        self.closed = true;
        drive(
            || {
                let status = self.runtime.close_step(std::mem::take(&mut explicit))?;
                Ok(self.runtime.outcome(status))
            },
            interval,
            retries,
        )
    }
}
