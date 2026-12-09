//! Session receipts and terminal evidence projection.
//! This module is not an execution graph. The ledger never owns native media.
mod bundle;
pub(super) mod lifecycle;
use lifecycle::{Proof, Session};
use super::resources::transport::EvidencePeer;
use splitcast_zero_reactive::{Error, Result};
use std::{cell::{Cell, RefCell}, collections::BTreeMap, path::PathBuf, rc::Rc};

pub(super) struct Receipts {
    pub journal_retired: Cell<bool>,
    pub session: RefCell<Session>,
    pub graceful: Cell<bool>,
    pub failures: RefCell<BTreeMap<&'static str, String>>,
    pub identity: RefCell<Option<(String, PathBuf)>>,
}
#[derive(Clone)]
pub(super) struct Report(Rc<Receipts>);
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

impl Report {
    pub fn finish(&self, config: super::config::Config, stop: super::config::Stop,
        endpoint: &EvidencePeer, retired: bool, result: anyhow::Result<()>) -> anyhow::Result<()> {
        use anyhow::{Context, ensure};
        use std::sync::atomic::Ordering;
        use super::config::Mode;
        let super::config::Config { budget, mode, production_backend } = config;
        let (profile, seconds) = (budget.profile, budget.seconds);
        let (run_id, dir) = self.identity().context("session directory was not created")?;
        {
            let mut s = self.session.borrow_mut();
            if stop.0.load(Ordering::Relaxed) { s.note_operator_stop(); }
            s.cleanup(self.media_ok());
        }
        let collected = if !retired {
            // Return promptly to terminate the isolated process; leaked control
            // pipes must close before collecting remote terminal evidence.
            Err(anyhow::anyhow!("unretired host closure; remote evidence collection deferred to offline recovery"))
        } else if let Some(ssh) = endpoint.endpoint() {
            bundle::collect(&ssh, &run_id, dir.parent().context("run directory missing")?,
                self.media_ok() && self.auth_ok(), production_backend.is_some(), seconds).map(Some)
        } else { Ok(None) };
        if let Err(e) = &collected { self.fail("remote_evidence", format!("{e:#}")); }
        if let Ok(Some(report)) = &collected {
            let mut s = self.session.borrow_mut();
            if s.completion.receiver_exit == Proof::Verified {
                s.completion.receiver_playout = if report["receiver_playout"] == true { Proof::Verified } else { Proof::Failed };
            }
            s.completion.recording_verified = if report["recording_verified"] == true { Proof::Verified } else { Proof::Failed };
            if production_backend.is_some() {
                s.completion.production_verified = if s.completion.production_flush == Proof::Verified
                    && report["production_verified"] == true { Proof::Verified } else { Proof::Failed };
            }
        }
        let media_ok = self.media_ok() && self.auth_ok() && collected.is_ok();
        let evidence_ok = self.journal_retired.get() && !self.failures.borrow().contains_key("journal");
        let mut report = self.session.borrow_mut().terminal(evidence_ok, media_ok, &run_id);
        report["profile"] = serde_json::json!(profile.name());
        if !profile.detailed() {
            report["diagnostic_pass"] = serde_json::json!(false);
            report["product_pass"] = report["completion_verified"].clone();
        }
        if let Ok(Some(remote)) = &collected {
            report["audio_signal_observed"] = remote["audio_signal_observed"].clone();
            if production_backend.is_some() {
                report["production_performance_gate"] = remote["production"]["performance_gate"].clone();
            }
        }
        report["failures"] = serde_json::json!({
            "media": self.failures.borrow().get("media"),
            "authorization": self.failures.borrow().get("authorization"),
            "journal": self.failures.borrow().get("journal"),
            "remote_evidence": self.failures.borrow().get("remote_evidence"),
            "runtime": self.failures.borrow().get("runtime"),
            "production": self.failures.borrow().get("production"),
        });
        super::resources::evidence::write_status(&dir, &report)?;
        println!("ZC_SESSION_STATUS {report}");
        if mode == Mode::Remote {
            println!("ZC_RECORDING_REMOTE ~/.local/share/splitcast-zero/runs/{run_id}/recorder/recording.mkv");
        }
        result?;
        collected?;
        ensure!(self.media_ok() && self.auth_ok() && evidence_ok && report["completion_verified"] == true,
            "session incomplete: inspect run evidence");
        Ok(())
    }
}
