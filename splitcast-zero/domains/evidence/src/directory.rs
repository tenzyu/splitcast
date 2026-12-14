use anyhow::{Context, Result};
use std::{fs::{self, DirBuilder, File, OpenOptions}, io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt}, path::{Path, PathBuf}};
use serde_json::Value;
use splitcast_zero_reactive::{Access, Resource, Retirement};
use super::{host, HostResult, Report};

pub fn run_id() -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("run identity entropy: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Immutable identity of a run, independently owned from its writer.
pub struct RunDirectory {
    pub id: String,
    pub root: PathBuf,
    pub sender: PathBuf,
}
impl RunDirectory {
    pub fn create_default() -> Result<Self> {
        let root = match std::env::var_os("ZC_EVIDENCE_ROOT") {
            Some(path) => PathBuf::from(path),
            None => {
                let state = match std::env::var_os("XDG_STATE_HOME") {
                    Some(path) => PathBuf::from(path),
                    None => PathBuf::from(std::env::var_os("HOME").context("HOME required")?).join(".local/state"),
                };
                state.join("splitcast-zero/runs")
            }
        };
        Self::create(&root)
    }
    pub fn create(base: &Path) -> Result<Self> {
        let id = run_id()?;
        fs::create_dir_all(base)?;
        let root = base.join(&id);
        DirBuilder::new().mode(0o700).create(&root)?;
        let sender = root.join("sender");
        DirBuilder::new().mode(0o700).create(&sender)?;
        Ok(Self { id, root, sender })
    }
}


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


pub fn write_status(dir: &Path, status: &Value) -> Result<()> {
    let pending = dir.join("session-status.tmp");
    let final_path = dir.join("session-status.json");
    let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&pending)?;
    serde_json::to_writer(&mut file, status)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    fs::rename(&pending, &final_path)?;
    if let Err(error) = File::open(dir).and_then(|d| d.sync_all()) {
        let _ = fs::remove_file(&final_path);
        return Err(error).context("session status visibility not durable");
    }
    Ok(())
}
