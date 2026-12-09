//! An owned, non-routing tap of the launched game's PipeWire playback stream.
//! Device-clock correction remains in flestr. Pipe read timestamps are
//! callback-arrival observations, never claimed as hardware timestamps.
use anyhow::{Context, Result, ensure, bail};
use flestr::{CaptureClock, SenderHandle, media::{ClockObservationSource, DeviceClockObservation}};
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

#[derive(Debug)]
pub(crate) struct AudioSummary {
    pub frames: u64,
    pub nonzero_frames: u64,
}

pub(crate) struct AudioCapture {
    child: Child,
    stop: Arc<AtomicBool>,
    stats: Arc<Stats>,
    worker: Option<JoinHandle<Result<()>>>,
    started: Instant,
}

impl AudioCapture {
    pub(crate) fn start(serial: u64, handle: &SenderHandle, clock: CaptureClock) -> Result<Self> {
        let mut input = handle.take_clocked_pcm_input().context("missing clocked PCM producer")?;
        let mut child = Command::new("pw-record").args([
            "--raw", "--format=s16", "--rate=48000", "--channels=2", "--channel-map=Stereo",
            "--latency=20ms", "--target", &serial.to_string(),
            "--properties", "{ node.name = splitcast-zero-game-audio node.dont-fallback = true node.dont-reconnect = true node.dont-move = true node.linger = false }",
            "-",
        ]).process_group(0).stdin(Stdio::null()).stdout(Stdio::piped())
            .stderr(Stdio::inherit()).spawn().context("start scoped PipeWire tap")?;
        let mut pipe = child.stdout.take().context("missing PCM stdout")?;
        let fd = pipe.as_raw_fd();
        if unsafe { libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) } < 0 {
            let _ = child.kill(); let _ = child.wait();
            return Err(std::io::Error::last_os_error()).context("nonblocking PCM pipe");
        }
        let stop = Arc::new(AtomicBool::new(false));
        let stats = Arc::new(Stats::default());
        let started = Instant::now();
        let (halt, counters) = (stop.clone(), stats.clone());
        let worker = thread::spawn(move || -> Result<()> {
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
                if now <= clock.origin { continue; }
                let trim = if begin < clock.origin {
                    ((clock.origin - begin).as_nanos() * u128::from(HZ) / 1_000_000_000) as usize
                } else { 0 }.min(FRAMES);
                let pcm: Vec<i16> = bytes[trim*CHANNELS*2..].chunks_exact(2)
                    .map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
                if pcm.is_empty() { continue; }
                if previous_end.is_none() {
                    let elapsed = begin.saturating_duration_since(clock.origin).as_micros() as u64;
                    input.insert_initial_silence(elapsed).map_err(|_| anyhow::anyhow!("initial PCM alignment rejected"))?;
                }
                let frames = (pcm.len()/CHANNELS) as u64;
                let nonzero = pcm.chunks_exact(CHANNELS).filter(|f| f.iter().any(|s| *s != 0)).count() as u64;
                let end = position + frames;
                let sender_us = clock.sender_time_us(now);
                ensure!(previous_end.is_none_or(|p| sender_us >= p), "audio arrival clock reversed");
                input.try_submit(position, pcm, DeviceClockObservation {
                    device_epoch: 0, sample_position: end, sender_us,
                    source: ClockObservationSource::CallbackArrival,
                }).map_err(|_| anyhow::anyhow!("clocked PCM ingress refused; no silent drop"))?;
                position = end;
                previous_end = Some(sender_us);
                counters.frames.store(position, Relaxed);
                counters.nonzero.fetch_add(nonzero, Relaxed);
                counters.last_ms.store(started.elapsed().as_millis() as u64, Relaxed);
            }
            Ok(())
        });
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

    pub(crate) fn finish(mut self) -> Result<AudioSummary> {
        self.stop.store(true, Relaxed);
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.worker.take().context("missing audio worker")?.join()
            .map_err(|_| anyhow::anyhow!("audio worker panicked"))??;
        let frames = self.stats.frames.load(Relaxed);
        let nonzero = self.stats.nonzero.load(Relaxed);
        println!("ZC_GAME_AUDIO_SUMMARY frames={frames} nonzero_frames={nonzero} rate={HZ} channels=2");
        ensure!(frames > 0, "no game PCM submitted");
        Ok(AudioSummary { frames, nonzero_frames: nonzero })
    }
}
impl Drop for AudioCapture {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(worker) = self.worker.take() { let _ = worker.join(); }
    }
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
