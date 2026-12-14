use super::journal::{Closing, Journal};
use splitcast_zero_evidence::{Profile, Report, RunDirectory, host, HostResult};
use splitcast_zero_reactive::{Access, Ref, Resource, Retirement};
use std::{cell::{RefCell, RefMut}, time::Duration};

#[derive(Clone, PartialEq, Eq)]
pub struct JournalSpec {
    pub records: u64,
    pub profile: Profile,
    pub report: Report,
}

pub struct JournalWriter {
    state: RefCell<Writer>,
}
enum Writer {
    Open(Journal),
    Closing(Closing),
    Closed,
}
impl JournalWriter {
    pub(super) fn active(&self) -> HostResult<RefMut<'_, Journal>> {
        RefMut::filter_map(self.state.borrow_mut(), |state| match state {
            Writer::Open(journal) => Some(journal),
            _ => None,
        }).map_err(|_| splitcast_zero_evidence::host_error("journal closed"))
    }
}
impl Resource for JournalWriter {
    type Props = JournalSpec;
    type Inputs = Ref<RunDirectory>;
    fn mount(p: &JournalSpec, run: &Self::Inputs, a: &Access<'_>) -> HostResult<Self> {
        Ok(Self { state: RefCell::new(Writer::Open(host(Journal::open_run(a.get(run)?, p.records, p.profile))?)) })
    }
    fn retire(&mut self, p: &JournalSpec, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Retirement> {
        let state = self.state.get_mut();
        if matches!(state, Writer::Open(_)) {
            let Writer::Open(journal) = std::mem::replace(state, Writer::Closed) else { unreachable!() };
            *state = Writer::Closing(journal.close());
        }
        let Writer::Closing(writer) = state else {
            return Err(splitcast_zero_evidence::host_error("missing journal owner"));
        };
        let ok = p.report.media_ok() && p.report.graceful.get();
        if let Err(e) = writer.finish(ok, Duration::from_secs(5))? {
            p.report.fail("journal", e);
        }
        *state = Writer::Closed;
        p.report.journal_retired.set(true);
        Ok(Retirement::Ready)
    }
}
