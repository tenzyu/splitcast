//! Session receipts and an independent close policy. No media handles or scheduler.
use super::{Closing, DrainPermit};
use super::lifecycle::Session;
use splitcast_zero_reactive::{Error, Result};
use std::{cell::{Cell, RefCell}, collections::BTreeMap, path::PathBuf, rc::Rc};

pub struct Receipts {
    pub journal_retired: Cell<bool>,
    pub session: RefCell<Session>,
    failures: RefCell<BTreeMap<&'static str, String>>,
    pub identity: RefCell<Option<(String, PathBuf)>>,
}
#[derive(Clone)]
pub struct Report(Rc<Receipts>, Rc<Closing>);
impl PartialEq for Report { fn eq(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) } }
impl Eq for Report {}
impl std::ops::Deref for Report {
    type Target = Receipts;
    fn deref(&self) -> &Receipts { &self.0 }
}
impl Report {
    pub fn prepare(remote: bool, production: bool) -> (Self, DrainPermit) {
        let (closing, permit) = Closing::new();
        let receipts = Receipts {
            journal_retired: Cell::new(false),
            session: RefCell::new(Session::new(remote, production)),
            failures: RefCell::new(BTreeMap::new()),
            identity: RefCell::new(None),
        };
        (Self(Rc::new(receipts), closing), permit)
    }
    pub fn closing(&self) -> &Closing { &self.1 }
    pub fn failures(&self) -> std::cell::Ref<'_, BTreeMap<&'static str, String>> {
        self.failures.borrow()
    }
    fn fail(&self, scope: &'static str, e: impl std::fmt::Display) {
        let message = e.to_string();
        eprintln!("ZC_RESOURCE_FAILURE {scope}: {message}");
        self.failures.borrow_mut().entry(scope).and_modify(|old| {
            old.push_str("; "); old.push_str(&message);
        }).or_insert(message);
    }
    pub fn abort_media(&self, e: impl std::fmt::Display) {
        self.closing().abort();
        self.fail("media", e);
    }
    pub fn media_failed(&self, e: impl std::fmt::Display) {
        self.closing().invalidate();
        self.fail("media", e);
    }
    pub fn runtime_failed(&self, e: impl std::fmt::Display) {
        self.closing().invalidate();
        self.fail("runtime", e);
    }
    pub fn authorization_failed(&self, e: impl std::fmt::Display) {
        self.closing().invalidate();
        self.fail("authorization", e);
    }
    pub fn production_failed(&self, e: impl std::fmt::Display) {
        self.fail("production", e);
    }
    pub fn journal_failed(&self, e: impl std::fmt::Display) {
        self.fail("journal", e);
    }
    pub fn remote_evidence_failed(&self, e: impl std::fmt::Display) {
        self.fail("remote_evidence", e);
    }
    pub fn media_ok(&self) -> bool {
        let failures = self.failures.borrow();
        !failures.contains_key("media") && !failures.contains_key("runtime")
    }
    pub fn auth_ok(&self) -> bool { !self.failures.borrow().contains_key("authorization") }
    pub fn identity(&self) -> Result<(String, PathBuf)> {
        self.identity.borrow().clone().ok_or_else(|| Error::new("run identity unavailable"))
    }
}

#[cfg(test)]
mod tests {
    use super::Report;

    #[test]
    fn close_policy_matches_prefix_history() {
        // All four-event words over admission, abort, media loss and optional
        // output loss. The oracle uses only event history, never host state.
        for word in 0..256 {
            let (report, permit) = Report::prepare(true, true);
            let mut permit = Some(permit);
            let peer = report.clone();
            let mut admitted = false;
            let mut aborted = false;
            let mut lost = false;
            for index in 0..4 {
                match (word >> (2 * index)) & 3 {
                    0 => {
                        if let Some(token) = permit.take() {
                            token.admit();
                            admitted = !lost;
                        }
                    }
                    1 => { peer.abort_media("abort"); aborted = true; }
                    2 => { peer.media_failed("loss"); lost = true; }
                    _ => peer.production_failed("optional"),
                }
                let drain = admitted && !aborted;
                assert_eq!(report.closing().draining(), drain, "word {word}, event {index}");
                assert_eq!(report.closing().can_seal(), drain && !lost, "word {word}, event {index}");
            }
        }
    }

    #[test]
    fn receipt_edits_cannot_direct_retirement() {
        let (report, permit) = Report::prepare(true, false);
        assert!(!report.closing().draining());
        permit.admit();
        report.journal_failed("observer");
        report.failures.borrow_mut().insert("media", "synthetic diagnostic".into());
        assert!(report.closing().can_seal());
        report.runtime_failed("pending");
        report.failures.borrow_mut().clear();
        assert!(report.closing().draining());
        assert!(!report.closing().can_seal());
    }
}
