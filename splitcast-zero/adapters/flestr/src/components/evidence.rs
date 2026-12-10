use super::journal::Journal;
use splitcast_zero_evidence::{Profile, Report, RunDirectory, host, HostResult};
use splitcast_zero_reactive::{Access, Ref, Resource, Retirement};
use std::{cell::RefCell, time::Duration};

#[derive(Clone, PartialEq, Eq)]
pub struct JournalSpec {
    pub records: u64,
    pub profile: Profile,
    pub report: Report,
}

pub struct JournalWriter {
    pub(super) journal: RefCell<Option<Journal>>,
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
