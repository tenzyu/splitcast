//! SSH is only the reliable envelope exchange and receiver lifetime owner.
//! All connectivity checks, nomination, authentication and media use flestr UDP.
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use flestr_core::{PeerKeys, InstantUs};
use flestr_net::{Driver, IceGatherConfig, IceOffer, DEFAULT_BUFFER_BYTES,
    signaling::{SignalingPayload, SignalingRole, SignalingSession, OutboundEnvelope, MAX_ENVELOPE_BYTES}};
use std::{io::{BufRead, BufReader, Read, Write}, net::{Ipv4Addr, SocketAddr, SocketAddrV4, ToSocketAddrs}, path::Path,
    os::unix::process::CommandExt, process::{Child, Command, Stdio}, sync::mpsc, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};

pub struct ReceiverProcess(Child, std::rc::Rc<components::ReceiverSession>);

impl ReceiverProcess {
    fn new(child: Child, run: &str) -> Self {
        Self(child, std::rc::Rc::new(components::ReceiverSession::new(run)))
    }

    pub fn drained(&self) -> bool {
        self.1.drained()
    }

    pub fn poll_exit(&mut self) -> Result<Option<std::process::ExitStatus>> {
        Ok(self.0.try_wait()?)
    }

    pub fn request_abort(&mut self) {
        self.1.abort();
        drop(self.0.stdin.take());
    }

    /// Close the local control pipe and prove local SSH child exit.
    /// This is not a remote playout or recording receipt.
    pub fn abort_and_wait(&mut self) -> Result<()> {
        self.request_abort();
        wait_for_exit(&mut self.0, Duration::from_secs(5)).context("receiver abort exit unconfirmed")?;
        Ok(())
    }

    pub fn finish(&mut self) -> Result<()> {
        let status = wait_for_exit(&mut self.0, Duration::from_secs(12))
            .context("remote receiver drain timeout")?;
        ensure!(status.success(), "remote receiver exited: {status}");
        self.1.finish()
    }
}

impl Drop for ReceiverProcess {
    fn drop(&mut self) {
        // Closing the control stream requests remote cleanup. Killing SSH
        // first only proves the local child exited, not the remote receiver.
        self.request_abort();
        if let Ok(status) = wait_for_exit(&mut self.0, Duration::from_secs(5)) {
            eprintln!("ZC_SSH_EXIT status={status}");
            return;
        }
        eprintln!("ZC_SSH_CLEANUP_UNCONFIRMED");
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn wait_for_exit(child: &mut Child, timeout: Duration) -> Result<std::process::ExitStatus> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait()? { return Ok(status); }
        ensure!(Instant::now() < deadline, "receiver process did not exit in time");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn valid_ssh_host_alias(alias: &str) -> bool {
    alias.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && alias.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

fn private_bind(ip: Ipv4Addr) -> bool { ip.is_private() }

fn media_endpoint(addr: SocketAddr) -> bool {
    matches!(addr.ip(), std::net::IpAddr::V4(ip)
        if !tailnet_ip(ip) && !ip.is_loopback() && !ip.is_unspecified()
        && !ip.is_multicast() && !ip.is_link_local() && !ip.is_broadcast())
}

fn random_16() -> Result<[u8; 16]> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("signaling entropy: {e}"))?;
    Ok(bytes)
}

fn write_envelope(out: &mut impl Write, envelope: &OutboundEnvelope) -> Result<()> {
    writeln!(out, "{}", serde_json::json!({"envelope":URL_SAFE_NO_PAD.encode(&envelope.bytes)}))?;
    out.flush()?;
    Ok(())
}

fn read_envelope(line: &str) -> Result<Vec<u8>> {
    let value: serde_json::Value = serde_json::from_str(line)?;
    let encoded = value.get("envelope").and_then(|v|v.as_str()).context("expected signaling envelope")?;
    let bytes = URL_SAFE_NO_PAD.decode(encoded)?;
    ensure!(bytes.len() <= MAX_ENVELOPE_BYTES, "oversized envelope");
    Ok(bytes)
}

fn valid_run_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A validated, authenticated Tailnet SSH endpoint shared by the scenario's
/// control children. No media is sent through this command.
pub struct SshPeer {
    ip: Ipv4Addr,
    alias: String,
}

impl SshPeer {
    pub fn from_env() -> Result<Self> {
        let alias = optional_env("ZC_SIGNAL_SSH_HOST")?.unwrap_or_else(|| "production-host".to_owned());
        ensure!(valid_ssh_host_alias(&alias), "invalid SSH host alias");
        let ip: Ipv4Addr = match optional_env("ZC_SIGNAL_PEER")? {
            Some(value) => value.parse()?,
            None => {
                let mut cmd = Command::new("ssh");
                cmd.args(["-G", "-T", "--", &alias]);
                let config = short_output(cmd, "SSH host configuration")?;
                let host = config.lines().find_map(|line| line.strip_prefix("hostname "))
                    .context("missing SSH HostName")?;
                (host, 0).to_socket_addrs()
                    .context("resolve SSH HostName; configure MagicDNS or ZC_SIGNAL_PEER")?
                    .find_map(|a| match a {
                        SocketAddr::V4(v4) if tailnet_ip(*v4.ip()) => Some(*v4.ip()),
                        _ => None,
                    }).context("SSH HostName has no Tailnet IPv4; set ZC_SIGNAL_PEER")?
            }
        };
        ensure!(tailnet_ip(ip), "SSH signaling must target a Tailnet IPv4 address");
        Ok(Self { ip, alias })
    }

    pub fn command(&self, remote_command: &str) -> Command {
        let mut cmd = Command::new("ssh");
        cmd.process_group(0).args(["-T", "-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=yes",
            "-o", "ConnectTimeout=5", "-o", &format!("HostName={}", self.ip),
            "--", &self.alias, remote_command]);
        cmd
    }
}

fn optional_env(name: &str) -> Result<Option<String>> {
    match std::env::var(name) {
        Ok(value) => Ok(Some(value)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(error) => Err(error).with_context(|| format!("read {name}")),
    }
}

/// Only for preflight control commands. Signaling retains its bidirectional pipe.
fn short_output(mut command: Command, stage: &str) -> Result<String> {
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped())
        .stderr(Stdio::inherit()).spawn().with_context(|| stage.to_owned())?;
    let status = match wait_for_exit(&mut child, Duration::from_secs(15)) {
        Ok(status) => status,
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error).with_context(|| stage.to_owned());
        }
    };
    ensure!(status.success(), "{stage}: {status}");
    let mut output = String::new();
    child.stdout.take().context("missing preflight output")?.take(65_537)
        .read_to_string(&mut output)?;
    ensure!(output.len() <= 65_536, "{stage}: oversized response");
    Ok(output)
}

fn route_source(output: &str) -> Result<Ipv4Addr> {
    let mut words = output.split_whitespace();
    let ip = words.find(|word| *word == "src").and_then(|_| words.next())
        .context("IPv4 route has no source address")?.parse()?;
    ensure!(private_bind(ip), "ICE source must be RFC1918 IPv4");
    Ok(ip)
}

fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// Resolved once before the game is launched. No discovery on the media path.
#[derive(Clone)]
pub struct IceConfig {
    local: Ipv4Addr,
    peer: Ipv4Addr,
    stun: SocketAddrV4,
    keys: PeerKeys,
    receiver: String,
}

impl IceConfig {
    pub fn resolve(ssh: &SshPeer) -> Result<Self> {
        let stun = match optional_env("ZC_STUN")? {
            Some(value) => value.parse::<SocketAddrV4>()?,
            None => ("stun.l.google.com", 19302).to_socket_addrs()?
                .find_map(|addr| match addr {
                    SocketAddr::V4(v4) if media_endpoint(v4.into()) => Some(v4),
                    _ => None,
                }).context("STUN has no permitted IPv4 endpoint")?,
        };
        ensure!(media_endpoint(stun.into()) && stun.port()!=0,
            "STUN must be a non-Tailnet unicast endpoint");
        let local = match optional_env("ZC_ICE_BIND")? {
            Some(value) => value.parse()?,
            None => {
                let mut cmd = Command::new("ip");
                cmd.args(["-4", "route", "get", &stun.ip().to_string()]);
                route_source(&short_output(cmd, "local ICE route")?)?
            }
        };
        let peer = match optional_env("ZC_PEER_ICE_BIND")? {
            Some(value) => value.parse()?,
            None => route_source(&short_output(
                ssh.command(&format!("ip -4 route get {}", stun.ip())),
                "remote ICE route")?)?,
        };
        ensure!(private_bind(local) && private_bind(peer), "ICE binds must be RFC1918 IPv4 addresses");
        let receiver = match optional_env("ZC_PEER_RECEIVER")? {
            Some(value) => value,
            None => {
                let relative = std::env::var("ZC_PINNED_RECEIVER_RELATIVE")
                    .context("run the Nix package or set ZC_PEER_RECEIVER")?;
                ensure!(!relative.is_empty() && Path::new(&relative).components()
                    .all(|c| matches!(c, std::path::Component::Normal(_))),
                    "invalid pinned receiver relative path");
                let output = short_output(ssh.command(&format!(
                    "p=\"$HOME\"/{}; test -x \"$p\" && readlink -f -- \"$p\"",
                    quote(&relative))), "pinned remote receiver")?;
                output.trim_end().to_owned()
            }
        };
        ensure!(Path::new(&receiver).is_absolute() && !receiver.contains(['\n', '\r']),
            "ZC_PEER_RECEIVER must be an absolute remote executable path");
        let keys = PeerKeys::new(read_key("ZC_KEY_FILE", "local.key", true)?,
            read_key("ZC_PEER_KEY_FILE", "peer.pub", false)?);
        println!("ZC_ICE_CONFIG local={local} peer={peer} stun={stun} receiver={receiver}");
        Ok(Self { local, peer, stun, keys, receiver })
    }

    pub fn receiver(&self) -> &str { &self.receiver }
}

#[test]
fn route_source_rejects_nonprivate_and_missing_sources() {
    assert_eq!(route_source("8.8.8.8 via 10.0.0.1 dev eth0 src 10.0.0.2 uid 1000").unwrap(),
        "10.0.0.2".parse::<Ipv4Addr>().unwrap());
    for value in ["8.8.8.8 dev eth0", "8.8.8.8 src 100.64.1.2", "8.8.8.8 src 1.2.3.4",
        "8.8.8.8 src ::1", "8.8.8.8 src"] {
        assert!(route_source(value).is_err(), "{value}");
    }
    assert_eq!(quote("a'b"), "'a'\\''b'");
}

fn connect(ssh: &SshPeer, config: IceConfig, run_id: &str, stream_port: u16,
    lifetime_seconds: u64) -> Result<(Driver, PeerKeys, ReceiverProcess)> {
    ensure!(valid_run_id(run_id), "invalid run identity");
    ensure!((90..=3780).contains(&lifetime_seconds), "receiver lifetime outside supported bound");
    let IceConfig { local, peer, stun, keys, receiver: binary } = config;
    let room = run_id;
    let topic = SignalingSession::derive_topic("open.flestr-", &keys.local_public()?,
        &keys.remote_public()?, room.as_bytes());
    let session = SignalingSession::new(&keys, SignalingRole::Initiator, &topic, random_16()?)?;
    let pending = Driver::prepare_ice(IceGatherConfig {
        binds: &[(local, 0).into()], stun_servers: &[stun.into()],
        buffer_bytes: DEFAULT_BUFFER_BYTES, is_sender: true,
    })?;
    // Socket addresses and room are parsed/generated; the executable path is shell-quoted.
    // Do not log encrypted envelopes; remote telemetry stays on the receiver host.
    let script = include_str!("ice-receiver.sh");
    let command = format!("bash -c '{}' -- {room} {peer} {stun} '{}' {stream_port} {lifetime_seconds}",
        script.replace('\'', "'\\''"), binary.replace('\'', "'\\''"));
    let mut receiver = ReceiverProcess::new(ssh.command(&command)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn()?, room);
    let driver = exchange(pending, session, &mut receiver)?;
    ensure!(media_endpoint(driver.local_addr()?) && media_endpoint(driver.peer_addr()),
        "ICE nominated a prohibited Tailnet or non-unicast endpoint");
    println!("ICE_NOMINATED local={} peer={} stats={:?}",driver.local_addr()?,driver.peer_addr(),driver.ice_stats());
    Ok((driver, keys, receiver))
}

#[test]
fn ssh_host_alias_policy() {
    for alias in ["production-host", "receiver.example", "host_1"] {
        assert!(valid_ssh_host_alias(alias));
    }
    for alias in ["", "-oProxyCommand", "host user", "user@host", "host;command"] {
        assert!(!valid_ssh_host_alias(alias));
    }
}

#[test]
fn endpoint_policy() {
    assert!(private_bind("192.168.1.5".parse().unwrap()));
    assert!(private_bind("10.4.2.181".parse().unwrap()));
    for ip in ["100.64.0.1","0.0.0.0","127.0.0.1","8.8.8.8"] {
        assert!(!private_bind(ip.parse().unwrap()));
    }
    for addr in ["100.64.0.1:1","127.0.0.1:1","0.0.0.0:1","224.0.0.1:1"] {
        assert!(!media_endpoint(addr.parse().unwrap()));
    }
    assert!(media_endpoint("192.168.1.5:1".parse().unwrap()));
    assert!(media_endpoint("8.8.8.8:1".parse().unwrap()));
}

#[test]
fn envelope_wire_shape() {
    let bytes = [7; 32];
    let line = serde_json::json!({"envelope":URL_SAFE_NO_PAD.encode(bytes)}).to_string();
    assert_eq!(read_envelope(&line).unwrap(), bytes);
    assert!(read_envelope(r#"{"connected":true}"#).is_err());
}

#[test]
fn only_successful_receiver_finish_certifies_the_bound_recording() -> Result<()> {
    for (status, abort) in [(0, false), (0, true), (23, false)] {
        let child = Command::new("bash").args(["-c", &format!("exit {status}")]).spawn()?;
        let mut owner = ReceiverProcess::new(child, "run");
        let recording = owner.1.clone();
        assert!(!recording.drained());
        if abort { owner.request_abort(); }
        let expected = status == 0 && !abort;
        assert_eq!(owner.finish().is_ok(), expected);
        assert_eq!(owner.drained(), expected);
        drop(owner);
        assert_eq!(recording.drained(), expected);
    }
    Ok(())
}

#[test]
fn receiver_supervisor_exit_contract() -> Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let temp = std::env::temp_dir().join(format!("splitcast-ice-lifecycle-{}", hex::encode(random_16()?)));
    std::fs::DirBuilder::new().mode(0o700).create(&temp)?;
    struct Temp(std::path::PathBuf);
    impl Drop for Temp { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }
    let _temp = Temp(temp.clone());
    let data = temp.join(".local/share/splitcast-zero");
    std::fs::create_dir_all(&data)?;
    let fake = temp.join("receiver");
    let bash = Command::new("bash").args(["-c", "command -v bash"]).output()?;
    ensure!(bash.status.success(), "bash not available");
    let bash = std::str::from_utf8(&bash.stdout)?.trim();
    std::fs::write(&fake, format!("#!{bash}\n{}", r#"
set -eu
printf '%s' "$$" > fake-pid
read -r line
if [[ "$FAKE_MODE" == stubborn ]]; then trap '' TERM; fi
printf '%s\n' '{"envelope":"test"}'
printf '%s\n' 'status'
case "$FAKE_MODE" in
    normal) exit 0 ;;
    slow_stdout_eof) exec 1>&-; sleep 3; exit 0 ;;
    slow_stdout_error) exec 1>&-; sleep 3; exit 23 ;;
    error) exit 23 ;;
    *) exec sleep 60 ;;
esac
"#))?;
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o700))?;
    for (mode, expected) in [("normal", 0), ("slow_stdout_eof", 0), ("slow_stdout_error", 23), ("error", 23), ("eof", 1), ("stubborn", 1)] {
        let room = hex::encode(random_16()?);
        let mut child = ReceiverProcess::new(Command::new("bash").env("HOME", &temp)
            .env("FAKE_MODE", mode)
            .args(["-c", include_str!("ice-receiver.sh"), "--", &room, "127.0.0.1", ""])
            .arg(&fake).arg("0").arg("690")
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn()?, &room);
        let stdout = child.0.stdout.take().context("missing supervisor stdout")?;
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let mut line = String::new();
            let mut reader = BufReader::new(stdout);
            let result = reader.read_line(&mut line).map(|_|line);
            let _ = tx.send(result);
            let _ = std::io::copy(&mut reader, &mut std::io::sink());
        });
        child.0.stdin.as_mut().context("missing control stdin")?.write_all(b"test\n")?;
        let line = rx.recv_timeout(Duration::from_secs(3)).with_context(|| format!("{mode}: fake receiver handshake timeout"))??;
        ensure!(line.trim() == r#"{"envelope":"test"}"#, "unexpected envelope: {line}");
        let pid: u32 = std::fs::read_to_string(data.join("runs").join(&room).join("receiver/fake-pid"))?.parse()?;
        if expected == 1 { drop(child.0.stdin.take()); }
        let started = Instant::now();
        let status = wait_for_exit(&mut child.0, Duration::from_secs(8))?;
        ensure!(status.code() == Some(expected), "{mode}: {status}");
        ensure!(!std::path::Path::new(&format!("/proc/{pid}")).exists(), "{mode}: orphan receiver");
        let evidence = data.join("runs").join(&room).join("receiver");
        ensure!(evidence.join("receiver.log").is_file() && !data.join("receiver.log").exists(),
            "receiver evidence escaped run directory");
        if expected != 1 {
            ensure!(std::fs::read_to_string(evidence.join("receiver.log"))? == "status\n",
                "{mode}: telemetry missing or signaling envelope leaked");
        }
        println!("RECEIVER_LIFECYCLE {mode} status={status} elapsed_ms={} reaped=true", started.elapsed().as_millis());
    }
    Ok(())
}

// Exercise the same stdio edge with the real upstream CLI in CI.
fn exchange(pending: flestr_net::PendingIce, mut session: SignalingSession,
    receiver: &mut ReceiverProcess) -> Result<Driver> {
    let stdout = receiver.0.stdout.take().context("missing SSH stdout")?;
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut input = BufReader::new(stdout);
        loop {
            let mut line = String::new();
            match (&mut input).take((2 * MAX_ENVELOPE_BYTES) as u64).read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(n) if n >= 2 * MAX_ENVELOPE_BYTES => break,
                Ok(_) => {
                    if tx.send(read_envelope(&line)).is_err() {
                        // Continue draining SSH stdout until the remote process exits.
                        let _ = std::io::copy(&mut input, &mut std::io::sink());
                        break;
                    }
                }
            }
        }
    });
    let start = Instant::now();
    let epoch = InstantUs(SystemTime::now().duration_since(UNIX_EPOCH)?.as_micros() as u64);
    let now = || epoch.after(start.elapsed().as_micros() as u64);
    let out = receiver.0.stdin.as_mut().context("missing SSH stdin")?;
    write_envelope(out, &session.seal(now(), pending.local_offer().signal(SignalingRole::Initiator)?)?)?;
    let bytes = rx.recv_timeout(Duration::from_secs(55)).context("SSH signaling answer timeout or EOF")??;
    let answer = session.ingest(now(), &bytes)?.context("missing authenticated answer")?;
    ensure!(matches!(&answer.payload, SignalingPayload::Answer { .. }), "expected ICE answer");
    let remote = IceOffer::from_signal(answer.payload)?;
    write_envelope(out, &session.acknowledge_answer(now())?)?;
    drop(rx);
    // Keep SSH alive for remote lifetime only. The driver owns its own UDP socket.
    let driver = pending.complete(remote).context("native ICE nomination failed")?;
    Ok(driver)
}

#[test]
#[ignore = "requires the pinned upstream flestr-receiver executable, no hardware"]
fn ice_cli_interop() -> Result<()> {
    use flestr_core::KeyPair;
    let bin = std::env::var_os("ZC_TEST_RECEIVER").context("ZC_TEST_RECEIVER required")?;
    let tx_key = KeyPair::generate()?;
    let rx_key = KeyPair::generate()?;
    let keys = PeerKeys::new(tx_key.private, rx_key.public.clone());
    let room = hex::encode(random_16()?);
    let topic = SignalingSession::derive_topic("open.flestr-", &keys.local_public()?,
        &keys.remote_public()?, room.as_bytes());
    let session = SignalingSession::new(&keys, SignalingRole::Initiator, &topic, random_16()?)?;
    let temp = std::env::temp_dir().join(format!("splitcast-ice-{room}"));
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().mode(0o700).create(&temp)?;
    struct Temp(std::path::PathBuf);
    impl Drop for Temp { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }
    let _temp = Temp(temp.clone());
    let data = temp.join(".local/share/splitcast-zero");
    std::fs::create_dir_all(&data)?;
    std::fs::write(data.join("local.key"), hex::encode(rx_key.private))?;
    std::fs::write(data.join("peer.pub"), hex::encode(tx_key.public))?;
    let pending = Driver::prepare_ice(IceGatherConfig {
        binds: &["127.0.0.1:0".parse()?], stun_servers: &[],
        buffer_bytes: DEFAULT_BUFFER_BYTES, is_sender: true,
    })?;
    let mut receiver = ReceiverProcess::new(Command::new("bash").env("HOME", &temp)
        .args(["-c", include_str!("ice-receiver.sh"), "--", &room, "127.0.0.1", ""])
        .arg(bin).arg("0")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn()?, &room);
    let driver = exchange(pending, session, &mut receiver)?;
    ensure!(driver.local_addr()?.ip().is_loopback() && driver.peer_addr().ip().is_loopback());
    ensure!(driver.ice_stats().is_some());
    drop(receiver.0.stdin.take());
    let status = wait_for_exit(&mut receiver.0, Duration::from_secs(5))?;
    ensure!(!status.success(), "control EOF must not report a normal drain");
    println!("ICE_CLI_INTEROP_OK receiver_control_eof_reaped=true");
    Ok(())
}

fn tailnet_ip(ip:Ipv4Addr)->bool {
    let [a,b,_,_]=ip.octets();
    a==100 && (64..=127).contains(&b)
}

#[test]
fn tailnet_endpoint_range() {
    assert!(tailnet_ip(Ipv4Addr::new(100,64,0,1)));
    assert!(tailnet_ip(Ipv4Addr::new(100,127,255,254)));
    for ip in ["0.0.0.0","127.0.0.1","100.63.255.1","100.128.0.1","192.168.1.1","8.8.8.8"] {
        assert!(!tailnet_ip(ip.parse().unwrap()));
    }
}

fn read_key(var:&str, default_name:&str, private:bool)->Result<Vec<u8>> {
    use std::{io::Read,os::unix::fs::MetadataExt};
    let path = match std::env::var_os(var) {
        Some(path) => std::path::PathBuf::from(path),
        None => std::path::PathBuf::from(std::env::var_os("HOME").context("HOME required for Noise identity")?)
            .join(".local/share/splitcast-zero").join(default_name),
    };
    let mut file=std::fs::File::open(path).with_context(||format!("open {var}"))?;
    let meta=file.metadata()?;
    ensure!(meta.is_file() && meta.len()<=256,"invalid {var} file");
    if private {ensure!(meta.mode() & 0o077==0,"private key must not be group/world accessible");}
    let mut contents=String::new();
    (&mut file).take(257).read_to_string(&mut contents)?;
    let key=hex::decode(contents.trim()).with_context(||format!("invalid hex in {var}"))?;
    ensure!(key.len()==32,"expected 32-byte Noise key in {var}");
    Ok(key)
}

pub mod components;
