mod journal;
pub(in crate::session) use journal::{Journal, RunDirectory, AttemptOutcome, Record, Summary, write_status};
use super::super::{config::Profile, report::Report};
use super::{host, HostResult};
use splitcast_zero_reactive::{Access, Ref, Resource, Retirement};
use std::{cell::RefCell, time::Duration};

impl Resource for RunDirectory {
    type Props = Report;
    type Inputs = ();
    fn mount(report: &Report, _: &(), _: &Access<'_>) -> HostResult<Self> {
        let run = host(Self::create_default())?;
        *report.identity.borrow_mut() = Some((run.id.clone(), run.sender.clone()));
        println!("ZC_RUN_ID {} sender_evidence={}", run.id, run.sender.display());
        Ok(run)
    }
    fn retire(&mut self, _: &Report, _: &(), _: &Access<'_>) -> HostResult<Retirement> {
        // The evidence directory is durable output, not a temporary file.
        Ok(Retirement::Ready)
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(in crate::session) struct JournalSpec {
    pub records: u64,
    pub profile: Profile,
    pub report: Report,
}

pub(in crate::session) struct JournalWriter {
    pub(in crate::session::resources) journal: RefCell<Option<Journal>>,
}
impl Resource for JournalWriter {
    type Props = JournalSpec;
    type Inputs = Ref<RunDirectory>;
    fn mount(p: &JournalSpec, run: &Self::Inputs, a: &Access<'_>) -> HostResult<Self> {
        Ok(Self { journal: RefCell::new(Some(host(Journal::open_run(a.get(run)?, p.records, p.profile))?)) })
    }
    fn retire(&mut self, p: &JournalSpec, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Retirement> {
        if let Some(journal) = self.journal.get_mut().take() {
            let result = journal.finish(p.report.media_ok() && p.report.graceful.get(), Duration::from_secs(5));
            if let Err(e) = result { p.report.fail("journal", e); }
        }
        p.report.journal_retired.set(true);
        Ok(Retirement::Ready)
    }
}
