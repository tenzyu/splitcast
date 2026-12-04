use anyhow::{Context, Result, bail, ensure};
use std::sync::atomic::{AtomicBool, Ordering};
use splitcast_zero_native_ice::ProductionBackend;

const HELP: &str = "Usage: splitcast-zero run --diagnostic --seconds 3..600 [--loopback | --production software|gpu]\n\
Requires an authorized isolated R10 capture session (ZC_ISOLATED_PROBE=1).\n\
Ctrl+C requests a cooperative sender stop; it does not stop the game.\n\
Starts an isolated game, owns capture authorization and the remote recorder, then collects evidence.";

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn request_stop(_: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
}

fn install_stop_handler() -> Result<()> {
    // SAFETY: the handler has the C ABI and only writes a lock-free boolean.
    // The CLI exclusively owns its process signal disposition.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = request_stop as *const () as usize;
        action.sa_flags = libc::SA_RESTART;
        ensure!(libc::sigemptyset(&mut action.sa_mask) == 0, "sigemptyset failed");
        for signal in [libc::SIGINT, libc::SIGTERM] {
            if libc::sigaction(signal, &action, std::ptr::null_mut()) != 0 {
                return Err(std::io::Error::last_os_error()).context("install cooperative stop handler");
            }
        }
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Help,
    Run { seconds: u64, remote: bool, production: Option<ProductionBackend> },
}

fn parse(args: &[String]) -> Result<Command> {
    if args.is_empty() || args == ["--help"] || args == ["run", "--help"] {
        return Ok(Command::Help);
    }
    ensure!(args.first().is_some_and(|a| a == "run"), "unknown command");
    let mut diagnostic = false;
    let mut seconds = None;
    let mut remote = true;
    let mut production = None;
    let mut rest = args[1..].iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--diagnostic" if !diagnostic => diagnostic = true,
            "--loopback" if remote => remote = false,
            "--production" if production.is_none() => {
                production = Some(match rest.next().map(String::as_str) {
                    Some("software") => ProductionBackend::Software,
                    Some("gpu") => ProductionBackend::Gpu,
                    _ => bail!("--production requires software or gpu"),
                });
            }
            "--seconds" if seconds.is_none() => {
                let value = rest.next().context("missing --seconds value")?.parse::<u64>()?;
                ensure!((3..=splitcast_zero_native_ice::MAX_SECONDS).contains(&value), "diagnostic duration must be 3..600 seconds");
                seconds = Some(value);
            }
            _ => bail!("unknown or duplicate argument: {arg}"),
        }
    }
    ensure!(diagnostic, "only explicit isolated --diagnostic is available");
    ensure!(remote || production.is_none(), "production requires the remote receiver");
    Ok(Command::Run { seconds: seconds.context("--seconds is required")?, remote, production })
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match parse(&args)? {
        Command::Help => { println!("{HELP}"); Ok(()) }
        Command::Run { seconds, remote, production } => {
            ensure!(std::env::var("ZC_ISOLATED_PROBE").as_deref() == Ok("1"), "isolated test only");
            install_stop_handler()?;
            use splitcast_zero_native_ice::{Mode, run};
            run(if remote { Mode::Remote } else { Mode::Loopback }, seconds, production, &STOP)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(input: &[&str]) -> Vec<String> {
        input.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn explicit_scope_and_duration_are_required() {
        assert_eq!(parse(&args(&["--help"])).unwrap(), Command::Help);
        assert_eq!(parse(&args(&["run", "--diagnostic", "--seconds", "30", "--loopback"])).unwrap(),
            Command::Run { seconds: 30, remote: false, production: None });
        assert_eq!(parse(&args(&["run", "--diagnostic", "--seconds", "600"])).unwrap(),
            Command::Run { seconds: 600, remote: true, production: None });
        assert_eq!(parse(&args(&["run", "--diagnostic", "--seconds", "600", "--production", "software"])).unwrap(),
            Command::Run { seconds: 600, remote: true, production: Some(ProductionBackend::Software) });
        for bad in [
            &["run", "--diagnostic", "--seconds", "600", "--loopback", "--production", "software"][..],
            &["run", "--diagnostic", "--seconds", "600", "--production", "invalid"][..],
            &["run", "--seconds", "30"][..], &["run", "--diagnostic"][..],
            &["run", "--diagnostic", "--seconds", "601"][..],
            &["run", "--diagnostic", "--seconds", "30", "--seconds", "3"][..],
        ] { assert!(parse(&args(bad)).is_err()); }
    }

    #[test]
    fn actual_sigint_requests_stop_without_exit() -> Result<()> {
        install_stop_handler()?;
        STOP.store(false, Ordering::Relaxed);
        // Isolated test process; raise targets this process only.
        ensure!(unsafe { libc::raise(libc::SIGINT) } == 0, "raise failed");
        assert!(STOP.load(Ordering::Relaxed));
        Ok(())
    }
}
