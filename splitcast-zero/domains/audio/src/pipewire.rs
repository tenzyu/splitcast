//! An owned, non-routing tap of the launched game's PipeWire playback stream.
//! Device-clock correction remains in flestr. Pipe read timestamps are
//! callback-arrival observations, never claimed as hardware timestamps.
use anyhow::{Context, Result, ensure, bail};
use splitcast_zero_evidence::{AudioSummary, HostResult, host_error, lifecycle::join_until};
use super::PcmSink;
use serde_json::Value;
use std::{fs, io::{Read, ErrorKind}, os::fd::AsRawFd,
    os::unix::process::CommandExt, process::{Child, Command, Stdio},
    sync::{Arc, atomic::{AtomicBool, AtomicU64, Ordering::Relaxed}},
    thread::{self, JoinHandle}, time::{Duration, Instant}};

pub(crate) const HZ: u32 = 48_000;
const CHANNELS: usize = 2;
const FRAMES: usize = 480;
const BLOCK_BYTES: usize = FRAMES * CHANNELS * 2;

fn numeric(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

fn owned_group(pid: u64, group: u32) -> bool {
    let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else { return false };
    // comm can contain spaces and parentheses; pgrp is field five.
    stat.rsplit_once(')').and_then(|(_, rest)| rest.split_whitespace().nth(2))
        .and_then(|field| field.parse::<u32>().ok()) == Some(group)
}

fn candidates(graph: &Value, mut owned: impl FnMut(u64) -> bool) -> Vec<u64> {
    graph.as_array().into_iter().flatten().filter_map(|node| {
        if node["type"] != "PipeWire:Interface:Node" { return None; }
        let p = &node["info"]["props"];
        if p["media.class"] != "Stream/Output/Audio" { return None; }
        let client = numeric(&p["client.id"]).and_then(|id| {
            graph.as_array()?.iter().find(|n| numeric(&n["id"]) == Some(id)
                && n["type"] == "PipeWire:Interface:Client")
        });
        let pid = numeric(&p["application.process.id"]).or_else(||
            client.and_then(|c| numeric(&c["info"]["props"]["application.process.id"])))?;
        if !owned(pid) { return None; }
        // Only the osu playback stream is eligible, even within this launch group.
        let matches_osu = [p["application.name"].as_str(), p["node.name"].as_str(),
            p["application.process.binary"].as_str(),
            client.and_then(|c| c["info"]["props"]["application.name"].as_str())]
            .into_iter().flatten().any(|s| s.to_ascii_lowercase().contains("osu!"));
        if !matches_osu { return None; }
        numeric(&p["object.serial"]).filter(|serial| *serial > 0)
    }).collect()
}

pub(crate) fn discover(group: u32, stop: &AtomicBool) -> Result<u64> {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        ensure!(!stop.load(Relaxed), "audio discovery cancelled");
        let output = Command::new("timeout").args(["3", "pw-dump"])
            .stdin(Stdio::null()).output().context("inspect PipeWire graph")?;
        ensure!(output.status.success(), "pw-dump failed: {}", output.status);
        ensure!(output.stdout.len() <= 16 * 1024 * 1024, "oversized PipeWire graph");
        let graph: Value = serde_json::from_slice(&output.stdout)?;
        let serials = candidates(&graph, |pid| owned_group(pid, group));
        match serials.as_slice() {
            [serial] => return Ok(*serial),
            [] => (),
            _ => bail!("ambiguous owned osu! playback streams; refusing capture"),
        }
        ensure!(Instant::now() < deadline, "owned osu! PipeWire playback stream not found");
        thread::sleep(Duration::from_millis(250));
    }
}

#[derive(Default)]
struct Stats {
    frames: AtomicU64,
    nonzero: AtomicU64,
    last_ms: AtomicU64,
}

pub(crate) struct AudioCapture {
    child: Child,
    stop: Arc<AtomicBool>,
    stats: Arc<Stats>,
    worker: Option<JoinHandle<Result<()>>>,
    started: Instant,
}

impl AudioCapture {
    pub(crate) fn start(serial: u64, mut sink: impl PcmSink) -> Result<Self> {
        let origin = sink.origin();
        let mut child = Command::new("pw-record").args([
            "--raw", "--format=s16", "--rate=48000", "--channels=2", "--channel-map=Stereo",
            "--latency=20ms", "--target", &serial.to_string(),
            "--properties", "{ node.name = splitcast-zero-game-audio node.dont-fallback = true node.dont-reconnect = true node.dont-move = true node.linger = false }",
            "-",
        ]).process_group(0).stdin(Stdio::null()).stdout(Stdio::piped())
            .stderr(Stdio::inherit()).spawn().context("start scoped PipeWire tap")?;
        let Some(mut pipe) = child.stdout.take() else {
            stop_child(&mut child, Instant::now() + Duration::from_secs(5))?;
            bail!("missing PCM stdout");
        };
        let fd = pipe.as_raw_fd();
        if unsafe { libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) } < 0 {
            let error = std::io::Error::last_os_error();
            stop_child(&mut child, Instant::now() + Duration::from_secs(5))?;
            return Err(error).context("nonblocking PCM pipe");
        }
        let stop = Arc::new(AtomicBool::new(false));
        let stats = Arc::new(Stats::default());
        let started = Instant::now();
        let (halt, counters) = (stop.clone(), stats.clone());
        let worker = thread::Builder::new().spawn(move || -> Result<()> {
            let mut bytes = [0u8; BLOCK_BYTES];
            let mut filled = 0;
            let mut position = 0u64;
            let mut previous_end = None;
            while !halt.load(Relaxed) {
                match pipe.read(&mut bytes[filled..]) {
                    Ok(0) => { ensure!(halt.load(Relaxed), "PipeWire audio EOF"); break; }
                    Ok(n) => filled += n,
                    Err(e) if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::Interrupted => {
                        let mut poll = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
                        unsafe { libc::poll(&mut poll, 1, 20); }
                        continue;
                    }
                    Err(e) => return Err(e).context("read game PCM"),
                }
                if filled != BLOCK_BYTES { continue; }
                filled = 0;
                let now = Instant::now();
                let begin = now - Duration::from_millis(10);
                if now <= origin { continue; }
                let trim = if begin < origin {
                    ((origin - begin).as_nanos() * u128::from(HZ) / 1_000_000_000) as usize
                } else { 0 }.min(FRAMES);
                let pcm: Vec<i16> = bytes[trim*CHANNELS*2..].chunks_exact(2)
                    .map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
                if pcm.is_empty() { continue; }
                if previous_end.is_none() {
                    let elapsed = begin.saturating_duration_since(origin).as_micros() as u64;
                    sink.initial_silence(elapsed)?;
                }
                let frames = (pcm.len()/CHANNELS) as u64;
                let nonzero = pcm.chunks_exact(CHANNELS).filter(|f| f.iter().any(|s| *s != 0)).count() as u64;
                let end = position + frames;
                let sender_us = sink.sender_time_us(now);
                ensure!(previous_end.is_none_or(|p| sender_us >= p), "audio arrival clock reversed");
                sink.submit(position, pcm, end, sender_us)?;
                position = end;
                previous_end = Some(sender_us);
                counters.frames.store(position, Relaxed);
                counters.nonzero.fetch_add(nonzero, Relaxed);
                counters.last_ms.store(started.elapsed().as_millis() as u64, Relaxed);
            }
            Ok(())
        });
        let worker = match worker {
            Ok(worker) => worker,
            Err(error) => {
                stop_child(&mut child, Instant::now() + Duration::from_secs(5))?;
                return Err(error).context("spawn PCM worker");
            }
        };
        println!("ZC_GAME_AUDIO_SOURCE serial={serial} rate={HZ} channels=2 observation=CallbackArrival");
        Ok(Self { child, stop, stats, worker: Some(worker), started })
    }

    pub(crate) fn check(&mut self) -> Result<()> {
        ensure!(self.child.try_wait()?.is_none(), "owned PipeWire audio tap exited");
        ensure!(!self.worker.as_ref().is_none_or(|w| w.is_finished()), "game PCM producer stopped");
        let elapsed = self.started.elapsed().as_millis() as u64;
        ensure!(elapsed.saturating_sub(self.stats.last_ms.load(Relaxed)) <= 2_000,
            "no game PCM received for two seconds");
        Ok(())
    }

    pub(crate) fn finish(&mut self) -> HostResult<Result<AudioSummary>> {
        let deadline = Instant::now() + Duration::from_secs(5);
        self.stop.store(true, Relaxed);
        stop_child(&mut self.child, deadline)?;
        Ok(join_until(&mut self.worker, deadline)?.and_then(|()| self.summary()))
    }

    fn summary(&self) -> Result<AudioSummary> {
        let frames = self.stats.frames.load(Relaxed);
        let nonzero = self.stats.nonzero.load(Relaxed);
        println!("ZC_GAME_AUDIO_SUMMARY frames={frames} nonzero_frames={nonzero} rate={HZ} channels=2");
        ensure!(frames > 0, "no game PCM submitted");
        Ok(AudioSummary { frames, nonzero_frames: nonzero })
    }
}

fn stop_child(child: &mut Child, deadline: Instant) -> HostResult<()> {
    if child.try_wait()?.is_some() {
        return Ok(());
    }
    // Exit may race kill. Only a successful reap proves termination.
    let signal = child.kill();
    await_exit(deadline, || child.try_wait().map(|status| status.is_some()))
        .map_err(|e| host_error(format!("PCM child exit unknown: {e}, kill={signal:?}")))
}

fn await_exit(deadline: Instant, mut exited: impl FnMut() -> std::io::Result<bool>) -> HostResult<()> {
    while !exited()? {
        if Instant::now() >= deadline {
            return Err(host_error("child still running at deadline"));
        }
        thread::sleep(Duration::from_millis(1));
    }
    Ok(())
}

impl Drop for AudioCapture {
    fn drop(&mut self) {
        if self.worker.is_some() {
            // Fallback only. The runtime retains uncertain owners and never
            // treats this best-effort path as a retirement certificate.
            let _ = self.finish();
        }
    }
}

#[test]
fn wait_failure_and_timeout_are_not_exit_evidence() {
    let now = Instant::now();
    assert!(await_exit(now, || Err(std::io::Error::other("injected wait error"))).is_err());
    assert!(await_exit(now, || Ok(false)).is_err());
    assert!(await_exit(now, || Ok(true)).is_ok());
}

#[test]
fn owned_child_can_be_reaped_repeatedly() -> Result<()> {
    let mut child = Command::new("sleep").arg("10").spawn()?;
    stop_child(&mut child, Instant::now() + Duration::from_secs(2))?;
    stop_child(&mut child, Instant::now())?;
    assert!(child.try_wait()?.is_some());
    Ok(())
}

#[test]
fn only_unique_owned_osu_playback_node_is_selected() {
    let graph = serde_json::json!([
        {"id":1,"type":"PipeWire:Interface:Client","info":{"props":{"application.process.id":"42","application.name":"PipeWire ALSA [osu!]"}}},
        {"id":2,"type":"PipeWire:Interface:Node","info":{"props":{"client.id":1,"media.class":"Stream/Output/Audio","object.serial":123}}},
        {"id":3,"type":"PipeWire:Interface:Node","info":{"props":{"application.process.id":43,"application.name":"osu!","media.class":"Stream/Output/Audio","object.serial":124}}},
        {"id":4,"type":"PipeWire:Interface:Node","info":{"props":{"application.process.id":42,"application.name":"osu!","media.class":"Audio/Source","object.serial":125}}},
        {"id":5,"type":"PipeWire:Interface:Node","info":{"props":{"application.process.id":42,"application.name":"Browser","media.class":"Stream/Output/Audio","object.serial":126}}}
    ]);
    assert_eq!(candidates(&graph, |pid| pid == 42), vec![123]);
    assert!(candidates(&graph, |_| false).is_empty());
}
