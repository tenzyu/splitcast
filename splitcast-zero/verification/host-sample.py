#!/usr/bin/env python3
"""Read-only, unprivileged host counter sampler; no application or KMS control."""
import argparse
import glob
import hashlib
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import time

NAMES = {'osu!', 'osu-lazer', 'obs', 'jay', 'zc-obs-proxy', 'pipewire', 'wireplumber'}
ROOT = Path(__file__).resolve().parents[1]


def read(path):
    try:
        return Path(path).read_text().strip()
    except OSError:
        return None


def proc_sample(proc='/proc', explicit=()):
    result = []
    candidates = [(name, Path(proc)/str(pid)) for name, pid in explicit]
    if not explicit:
        candidates = [(None, p) for p in Path(proc).glob('[0-9]*')]
    for label, path in candidates:
        name = read(path/'comm')
        if not name or (label is None and name not in NAMES):
            continue
        raw = read(path/'stat')
        if raw is None:
            continue
        fields = raw[raw.rfind(')')+2:].split()
        try:
            result.append({'label': label or name, 'comm': name, 'pid': int(path.name),
                           'start_ticks': int(fields[19]), 'cpu_ticks': int(fields[11])+int(fields[12]),
                           'rss_pages': int(fields[21])})
        except (ValueError, IndexError):
            continue
    return result


def sys_paths():
    patterns = ('/sys/class/drm/card[0-9]*/gt_cur_freq_mhz',
                '/sys/class/drm/card[0-9]*/gt/gt*/rps_cur_freq_mhz',
                '/sys/class/drm/card[0-9]*/device/gpu_busy_percent',
                '/sys/class/thermal/thermal_zone*/temp',
                '/sys/class/powercap/intel-rapl*/energy_uj',
                '/sys/class/powercap/intel-rapl*/max_energy_range_uj',
                '/sys/devices/system/cpu/cpu[0-9]*/cpufreq/scaling_cur_freq')
    return sorted({p for pattern in patterns for p in glob.glob(pattern)})


def sample(paths, explicit):
    raw = read('/proc/stat')
    cpu = None if raw is None else [int(x) for x in raw.splitlines()[0].split()[1:]]
    return {'monotonic_ns': time.monotonic_ns(), 'realtime_ns': time.time_ns(), 'cpu_ticks': cpu,
            'processes': proc_sample(explicit=explicit), 'sysfs': {p: read(p) for p in paths}}


def command(*args):
    try:
        p = subprocess.run(args, cwd=ROOT, text=True, capture_output=True, timeout=20)
        return {'status': p.returncode, 'stdout': p.stdout.strip(), 'stderr': p.stderr.strip()}
    except (OSError, subprocess.TimeoutExpired) as e:
        return {'status': None, 'error': str(e)}


def digest(path):
    try:
        with path.open('rb') as f:
            return hashlib.file_digest(f, 'sha256').hexdigest()
    except OSError:
        return None


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--out', type=Path, required=True, help='new private evidence directory')
    p.add_argument('--seconds', type=float, default=180)
    p.add_argument('--interval', type=float, default=1)
    p.add_argument('--label', required=True)
    p.add_argument('--pid', action='append', default=[], help='explicit LABEL=PID (repeatable); otherwise discover known names')
    p.add_argument('--gpu-top', action='store_true', help='opt-in unprivileged intel_gpu_top; failure recorded')
    a = p.parse_args()
    if not (0 < a.interval <= a.seconds <= 3600):
        p.error('require 0 < interval <= seconds <= 3600')
    explicit = []
    for entry in a.pid:
        label, sep, pid = entry.partition('=')
        if not sep or not label or not pid.isdecimal() or int(pid) == 0:
            p.error('--pid requires LABEL=positive PID')
        explicit.append((label, int(pid)))
    os.umask(0o077)
    a.out.mkdir(mode=0o700, parents=False, exist_ok=False)
    paths = sys_paths()
    files = ['domains/capture/wayland/Cargo.lock', 'domains/capture/wayland/target/release/zc-obs-proxy', 'adapters/obs/build/splitcast-zero-obs.so']
    meta = {'label': a.label, 'uname': list(os.uname()), 'clock_ticks_per_second': os.sysconf('SC_CLK_TCK'),
            'page_bytes': os.sysconf('SC_PAGE_SIZE'), 'online_cpus': os.cpu_count(), 'seconds': a.seconds,
            'interval': a.interval, 'git_head': command('git', 'rev-parse', 'HEAD'),
            'git_status': command('git', 'status', '--porcelain'), 'obs_version': command('obs', '--version'),
            'launchers': {n: os.path.realpath(x) if (x := shutil.which(n)) else None for n in ('obs', 'osu-lazer', 'jay')},
            'files_sha256': {f: digest(ROOT/f) for f in files}, 'sysfs_paths': paths,
            'explicit_pids': explicit, 'warning': 'Raw counters, not presentation, input or encoded freshness evidence; missing process/sysfs data is not zero.'}
    (a.out/'metadata.json').write_text(json.dumps(meta, indent=2)+'\n')
    gpu = None
    gpu_status = {'requested': a.gpu_top, 'status': 'not_requested'}
    if a.gpu_top:
        try:
            gpu_log = (a.out/'intel-gpu-top.stderr').open('w')
            try:
                gpu = subprocess.Popen(['intel_gpu_top', '-J', '-s', '1000', '-o', str((a.out/'intel-gpu-top.json').resolve())],
                                       stdout=subprocess.DEVNULL, stderr=gpu_log)
                gpu_status['status'] = 'started'
            finally:
                gpu_log.close()
        except OSError as e:
            gpu_status.update(status='unavailable', error=str(e))
    start = time.monotonic()
    next_sample = start
    try:
        with (a.out/'samples.jsonl').open('w') as f:
            while True:
                f.write(json.dumps(sample(paths, explicit))+'\n'); f.flush()
                now = time.monotonic()
                if now >= start+a.seconds:
                    break
                next_sample = min(start+a.seconds, max(next_sample+a.interval, now))
                time.sleep(max(0, next_sample-time.monotonic()))
    finally:
        if gpu is not None:
            if gpu.poll() is None:
                gpu.send_signal(signal.SIGINT)
            try:
                gpu_status['returncode'] = gpu.wait(timeout=3)
            except subprocess.TimeoutExpired:
                gpu.kill(); gpu_status['returncode'] = gpu.wait()
        (a.out/'sampler-status.json').write_text(json.dumps(gpu_status, indent=2)+'\n')
    print(a.out)


if __name__ == '__main__':
    main()
