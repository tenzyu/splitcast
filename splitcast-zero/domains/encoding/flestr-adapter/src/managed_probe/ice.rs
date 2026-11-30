//! SSH is only the reliable envelope exchange and receiver lifetime owner.
//! All connectivity checks, nomination, authentication and media use flestr UDP.
use super::{read_key, tailnet_ip};
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use flestr::{PeerKeys, net::{Driver, IceGatherConfig, IceOffer, InstantUs, DEFAULT_BUFFER_BYTES,
    signaling::{SignalingPayload, SignalingRole, SignalingSession, OutboundEnvelope, MAX_ENVELOPE_BYTES}}};
use std::{io::{BufRead, BufReader, Read, Write}, net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    process::{Child, Command, Stdio}, sync::mpsc, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};

pub(super) struct ReceiverProcess(Child);

impl ReceiverProcess {
    pub(super) fn finish(&mut self) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(12);
        loop {
            if let Some(status) = self.0.try_wait()? {
                ensure!(status.success(), "remote receiver exited: {status}");
                return Ok(());
            }
            ensure!(Instant::now() < deadline, "remote receiver drain timeout");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for ReceiverProcess {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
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

pub(super) fn connect() -> Result<(Driver, PeerKeys, ReceiverProcess)> {
    let signal_ip: Ipv4Addr = std::env::var("ZC_SIGNAL_PEER").context("ZC_SIGNAL_PEER required")?.parse()?;
    let local: Ipv4Addr = std::env::var("ZC_ICE_BIND").context("ZC_ICE_BIND required")?.parse()?;
    let peer: Ipv4Addr = std::env::var("ZC_PEER_ICE_BIND").context("ZC_PEER_ICE_BIND required")?.parse()?;
    let stun: SocketAddrV4 = std::env::var("ZC_STUN").context("ZC_STUN IPv4:port required")?.parse()?;
    ensure!(tailnet_ip(signal_ip), "SSH signaling must target a Tailnet IPv4 address");
    ensure!(private_bind(local) && private_bind(peer), "ICE binds must be explicit RFC1918 IPv4 addresses");
    ensure!(media_endpoint(stun.into()) && stun.port()!=0, "STUN must be a non-Tailnet unicast endpoint");
    let keys = PeerKeys::new(read_key("ZC_KEY_FILE", true)?, read_key("ZC_PEER_KEY_FILE", false)?);
    let room = hex::encode(random_16()?);
    let topic = SignalingSession::derive_topic("open.flestr-", &keys.local_public()?,
        &keys.remote_public()?, room.as_bytes());
    let session = SignalingSession::new(&keys, SignalingRole::Initiator, &topic, random_16()?)?;
    let pending = Driver::prepare_ice(IceGatherConfig {
        binds: &[(local, 0).into()], stun_servers: &[stun.into()],
        buffer_bytes: DEFAULT_BUFFER_BYTES, is_sender: true,
    })?;
    // All interpolated values are parsed socket addresses or generated hex.
    // Do not log encrypted envelopes; remote telemetry stays on neko7.
    let script = format!(
        r#"set -euo pipefail
umask 077
cd "$HOME/.local/share/splitcast-zero"
: > receiver.log
"$HOME/.local/share/cargo/bin/flestr-receiver" --transport udp --signaling stdio --headless --signal-room {room} --bind {peer}:0 --stun {stun} --key-file local.key --peer-key-file peer.pub --stream-port 4570 --miss-policy gap-pass --exit-after-stream --playout-log receiver-playout.jsonl 2>receiver.stderr.log |
awk '/"envelope":/ {{print; fflush(); next}} {{print >> "receiver.log"; fflush("receiver.log")}}'
"#);
    let command = format!("bash -c '{}'", script.replace('\'', "'\\''"));
    let mut receiver = ReceiverProcess(Command::new("ssh")
        .args(["-T", "-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=yes",
            "-o", "ConnectTimeout=5", "-o", &format!("HostName={signal_ip}"),
            "neko7", &command])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn()?);
    let driver = exchange(pending, session, &mut receiver)?;
    ensure!(media_endpoint(driver.local_addr()?) && media_endpoint(driver.peer_addr()),
        "ICE nominated a prohibited Tailnet or non-unicast endpoint");
    println!("ICE_NOMINATED local={} peer={} stats={:?}",driver.local_addr()?,driver.peer_addr(),driver.ice_stats());
    Ok((driver, keys, receiver))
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

// Exercise the same stdio edge with the real upstream CLI in CI.
fn exchange(pending: flestr::net::PendingIce, mut session: SignalingSession,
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
    use flestr::net::KeyPair;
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
    std::fs::write(temp.join("local.key"), hex::encode(rx_key.private))?;
    std::fs::write(temp.join("peer.pub"), hex::encode(tx_key.public))?;
    let pending = Driver::prepare_ice(IceGatherConfig {
        binds: &["127.0.0.1:0".parse()?], stun_servers: &[],
        buffer_bytes: DEFAULT_BUFFER_BYTES, is_sender: true,
    })?;
    let mut receiver = ReceiverProcess(Command::new(bin).current_dir(&temp)
        .args(["--transport","udp","--signaling","stdio","--headless","--signal-room",&room,
            "--bind","127.0.0.1:0","--key-file","local.key","--peer-key-file","peer.pub",
            "--stream-port","0","--exit-after-stream"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn()?);
    let driver = exchange(pending, session, &mut receiver)?;
    ensure!(driver.local_addr()?.ip().is_loopback() && driver.peer_addr().ip().is_loopback());
    ensure!(driver.ice_stats().is_some());
    println!("ICE_CLI_INTEROP_OK");
    Ok(())
}
