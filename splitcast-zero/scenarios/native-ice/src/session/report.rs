//! Product terminal policy, separate from reusable receipt data.
mod bundle;
pub(super) use splitcast_zero_evidence::Report;
use splitcast_zero_evidence::lifecycle::Proof;
use splitcast_zero_transport::components::EvidencePeer;
/// Product projection of an independently owned capture receipt.
pub(super) fn capture_receipt(report: &Report, authority: &splitcast_zero_capture_control::Revocation) {
    let receipt = authority.receipt();
    report.session.borrow_mut().completion.authorization_released =
        if receipt.released { Proof::Verified } else { Proof::Unknown };
    if let Some(failure) = receipt.failure { report.fail("authorization", failure); }
}

pub(super) fn finish(report: &Report, config: super::config::Config, stop: super::config::Stop,
        endpoint: &EvidencePeer, retired: bool, result: anyhow::Result<()>) -> anyhow::Result<()> {
    use anyhow::{Context, ensure};
    use std::sync::atomic::Ordering;
    use super::config::Mode;
    let super::config::Config { budget, mode, production_backend } = config;
    let (profile, seconds) = (budget.profile, budget.seconds);
    let (run_id, dir) = report.identity().context("session directory was not created")?;
    {
        let mut s = report.session.borrow_mut();
        if stop.0.load(Ordering::Relaxed) { s.note_operator_stop(); }
        s.cleanup(report.media_ok());
    }
    let collected = if !retired {
        // Return promptly to terminate the isolated process; leaked control
        // pipes must close before collecting remote terminal evidence.
        Err(anyhow::anyhow!("unretired host closure; remote evidence collection deferred to offline recovery"))
    } else if let Some(ssh) = endpoint.endpoint() {
        bundle::collect(&ssh, &run_id, dir.parent().context("run directory missing")?,
            report.media_ok() && report.auth_ok(), production_backend.is_some(), seconds).map(Some)
    } else { Ok(None) };
    if let Err(e) = &collected { report.fail("remote_evidence", format!("{e:#}")); }
    if let Ok(Some(remote)) = &collected {
        let mut s = report.session.borrow_mut();
        if s.completion.receiver_exit == Proof::Verified {
            s.completion.receiver_playout = if remote["receiver_playout"] == true { Proof::Verified } else { Proof::Failed };
        }
        s.completion.recording_verified = if remote["recording_verified"] == true { Proof::Verified } else { Proof::Failed };
        if production_backend.is_some() {
            s.completion.production_verified = if s.completion.production_flush == Proof::Verified
                && remote["production_verified"] == true { Proof::Verified } else { Proof::Failed };
        }
    }
    let media_ok = report.media_ok() && report.auth_ok() && collected.is_ok();
    let evidence_ok = report.journal_retired.get() && !report.failures.borrow().contains_key("journal");
    let mut status = report.session.borrow_mut().terminal(evidence_ok, media_ok, &run_id);
    status["profile"] = serde_json::json!(profile.name());
    if !profile.detailed() {
        status["diagnostic_pass"] = serde_json::json!(false);
        status["product_pass"] = status["completion_verified"].clone();
    }
    if let Ok(Some(remote)) = &collected {
        status["audio_signal_observed"] = remote["audio_signal_observed"].clone();
        if production_backend.is_some() {
            status["production_performance_gate"] = remote["production"]["performance_gate"].clone();
        }
    }
    status["failures"] = serde_json::json!({
        "media": report.failures.borrow().get("media"),
        "authorization": report.failures.borrow().get("authorization"),
        "journal": report.failures.borrow().get("journal"),
        "remote_evidence": report.failures.borrow().get("remote_evidence"),
        "runtime": report.failures.borrow().get("runtime"),
        "production": report.failures.borrow().get("production"),
    });
    splitcast_zero_evidence::write_status(&dir, &status)?;
    println!("ZC_SESSION_STATUS {status}");
    if mode == Mode::Remote {
        println!("ZC_RECORDING_REMOTE ~/.local/share/splitcast-zero/runs/{run_id}/recorder/recording.mkv");
    }
    result?;
    collected?;
    ensure!(report.media_ok() && report.auth_ok() && evidence_ok && status["completion_verified"] == true,
        "session incomplete: inspect run evidence");
    Ok(())
}
