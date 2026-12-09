//! Native execution shell: authorize, drive the media loop, and record receipts.
use super::*;
use super::composition::{Bindings, Native, desired};
use splitcast_zero_reactive::{App, State, Status};

/// The only operator entrypoint. Keeps the original physical isolation guard.
/// Signal authority is static because native host declarations are retained.
pub fn run(profile: Profile, mode: Mode, seconds: u64, production_backend: Option<ProductionBackend>, stop: &'static AtomicBool) -> Result<()> {
    ensure!(std::env::var("ZC_ISOLATED_PROBE").as_deref()==Ok("1"), "isolated test only");
    ensure!(!cfg!(debug_assertions), "physical session requires --release");
    let budget = Budget::for_profile(profile, seconds)?;
    ensure!(mode == Mode::Remote || production_backend.is_none(), "production requires remote receiver");

    let facts = Facts::new(budget, mode, production_backend, stop);
    let streaming = State::new(true);
    let mut app = App::new(|scope| {
        let enabled = scope.read(&streaming);
        scope.declare(enabled.then(|| desired::<Native>(&facts)))
    });

    let result = (|| -> Result<()> {
        // Only readiness events poll a pending host. No per-frame rendering.
        loop {
            match app.settle(32)? {
                Status::Stable => break,
                Status::Pending(_) => {
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        }
        let mut live = app.get_slot(Native::SENDER)?.live.borrow_mut();
        let mut audio = app.get_slot(Native::AUDIO)?.audio.borrow_mut();
        let mut journal = app.get_slot(Native::JOURNAL)?.journal.borrow_mut();
        let source = app.get_slot(Native::SOURCE)?;
        let epoch = app.get_slot(Native::EPOCH)?;
        let mut link = app.get_slot(Native::LINK)?.inner.borrow_mut();
        let mut recorder = facts.remote().then(|| app.get_slot(Native::RECORDER).map(|r| r.inner.borrow_mut())).transpose()?;
        let mut production = production_backend.is_some().then(|| app.get_slot(Native::PRODUCTION).map(|r| r.inner.borrow_mut())).transpose()?;
        live.drive(&facts, source, &mut link, journal.as_mut().context("journal closed")?,
            epoch.epoch()?, audio.as_mut().context("audio closed")?,
            recorder.as_mut().and_then(|r| r.as_mut()), production.as_mut().and_then(|p| p.as_mut()))
    })();
    if let Err(e) = &result { facts.fail("media", format!("{e:#}")); }
    facts.graceful.set(result.is_ok());

    // An empty desired state. Retirement order is a property of the
    // committed graph, not a caller-maintained progress state machine.
    if app.runtime().fault().is_none() {
        streaming.set(false);
        match app.settle(32) {
            Ok(Status::Stable) => {},
            Ok(Status::Pending(k)) => facts.fail("runtime", format!("retirement pending: {k}")),
            Err(e) => facts.fail("runtime", e),
        }
    }
    // Failed/partial startup is not a successful shutdown. The generic
    // reverse dependency cleanup still visits mounted hosts after a fault.
    match app.shutdown() {
        Ok(Status::Stable) => {},
        Ok(Status::Pending(k)) => facts.fail("runtime", format!("shutdown pending: {k}")),
        Err(e) => facts.fail("runtime", e),
    }

    if app.runtime().mounted_len() != 0 {
        if let Some(capture) = facts.authorization.borrow().upgrade() {
            match capture.try_borrow_mut() {
                Ok(mut capture) => {
                    let result = capture.release();
                    facts.session.borrow_mut().completion.authorization_released =
                        if result.is_ok() { Proof::Verified } else { Proof::Unknown };
                    if let Err(e) = result { facts.fail("authorization", e); }
                }
                Err(_) => facts.fail("authorization", "emergency revocation unavailable: owner borrowed"),
            }
        }
        facts.fail("runtime", "unretired dependency closure quarantined until process exit");
    }

    let (run_id, dir) = facts.identity().context("session journal was not created")?;
    {
        let mut s = facts.session.borrow_mut();
        if stop.load(Ordering::Relaxed) { s.note_operator_stop(); }
        s.cleanup(facts.media_ok());
    }
    let collected = if app.runtime().mounted_len() != 0 {
        // Return promptly to terminate the isolated process; leaked control
        // pipes must close before collecting remote terminal evidence.
        Err(anyhow::anyhow!("unretired host closure; remote evidence collection deferred to offline recovery"))
    } else if let Some(ssh) = facts.ssh.borrow().as_ref() {
        bundle::collect(ssh, &run_id, dir.parent().context("run directory missing")?,
            facts.media_ok() && facts.auth_ok(), production_backend.is_some(), seconds).map(Some)
    } else { Ok(None) };
    if let Err(e) = &collected { facts.fail("remote_evidence", format!("{e:#}")); }
    if let Ok(Some(report)) = &collected {
        let mut s = facts.session.borrow_mut();
        if s.completion.receiver_exit == Proof::Verified {
            s.completion.receiver_playout = if report["receiver_playout"] == true { Proof::Verified } else { Proof::Failed };
        }
        s.completion.recording_verified = if report["recording_verified"] == true { Proof::Verified } else { Proof::Failed };
        if production_backend.is_some() {
            s.completion.production_verified = if s.completion.production_flush == Proof::Verified
                && report["production_verified"] == true { Proof::Verified } else { Proof::Failed };
        }
    }
    let media_ok = facts.media_ok() && facts.auth_ok() && collected.is_ok();
    let evidence_ok = facts.journal_retired.get() && !facts.failures.borrow().contains_key("journal");
    let mut report = facts.session.borrow_mut().terminal(evidence_ok, media_ok, &run_id);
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
        "media": facts.failures.borrow().get("media"),
        "authorization": facts.failures.borrow().get("authorization"),
        "journal": facts.failures.borrow().get("journal"),
        "remote_evidence": facts.failures.borrow().get("remote_evidence"),
        "runtime": facts.failures.borrow().get("runtime"),
        "production": facts.failures.borrow().get("production"),
    });
    crate::journal::write_status(&dir, &report)?;
    println!("ZC_SESSION_STATUS {report}");
    if mode == Mode::Remote {
        println!("ZC_RECORDING_REMOTE ~/.local/share/splitcast-zero/runs/{run_id}/recorder/recording.mkv");
    }
    result?;
    collected?;
    ensure!(facts.media_ok() && facts.auth_ok() && evidence_ok && report["completion_verified"] == true,
        "session incomplete: inspect run evidence");
    Ok(())
}
