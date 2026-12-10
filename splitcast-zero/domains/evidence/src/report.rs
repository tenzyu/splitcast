//! Receipt aggregation only. No media handles, worker ownership or scheduler.
use super::lifecycle::Session;
use splitcast_zero_reactive::{Error, Result};
use std::{cell::{Cell, RefCell}, collections::BTreeMap, path::PathBuf, rc::Rc};

pub struct Receipts {
    pub journal_retired: Cell<bool>,
    pub session: RefCell<Session>,
    pub graceful: Cell<bool>,
    pub failures: RefCell<BTreeMap<&'static str, String>>,
    pub identity: RefCell<Option<(String, PathBuf)>>,
}
#[derive(Clone)]
pub struct Report(Rc<Receipts>);
impl PartialEq for Report { fn eq(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) } }
impl Eq for Report {}
impl std::ops::Deref for Report {
    type Target = Receipts;
    fn deref(&self) -> &Receipts { &self.0 }
}
impl Report {
    pub fn new(remote: bool, production: bool) -> Self {
        Self(Rc::new(Receipts {
            journal_retired: Cell::new(false),
            session: RefCell::new(Session::new(remote, production)),
            graceful: Cell::new(false), failures: RefCell::new(BTreeMap::new()),
            identity: RefCell::new(None),
        }))
    }
    pub fn fail(&self, scope: &'static str, e: impl std::fmt::Display) {
        let message = e.to_string();
        eprintln!("ZC_RESOURCE_FAILURE {scope}: {message}");
        self.failures.borrow_mut().entry(scope).and_modify(|old| {
            old.push_str("; "); old.push_str(&message);
        }).or_insert(message);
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
