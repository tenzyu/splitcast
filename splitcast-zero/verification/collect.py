#!/usr/bin/env python3
"""Retained-pin trial evidence; output PTS is not source or panel identity."""
import argparse
import collections
import json
import math
import pathlib
import re
import statistics
import subprocess


def rows(path, marker):
    for line in pathlib.Path(path).read_text(errors='replace').splitlines():
        if marker in line:
            yield dict(re.findall(r'(\w+)=([\w.-]+)', line.split(marker, 1)[1]))


def stats(values):
    v = sorted(values)
    if not v:
        return None
    return dict(n=len(v), p50=statistics.median(v), p95=v[math.ceil(.95*len(v))-1],
                p99=v[math.ceil(.99*len(v))-1], max=v[-1])


def join(proxy, obs):
    text = pathlib.Path(proxy).read_text(errors='replace')
    draws = list(rows(obs, '[splitcast-zero] draw '))
    acquired = list(rows(obs, '[splitcast-zero] acquired '))
    offered = {int(r['generation']) for r in rows(proxy, 'ZC_PIN ')}
    completed = {int(r['generation']) for r in rows(proxy, 'ZC_PIN_DONE ') if r['result'] == '1'}
    by_tick = collections.defaultdict(set)
    for d in draws:
        by_tick[int(d['tick_ns'])].add((int(d['session']), int(d['generation'])))
    frames = [next(iter(ids)) for _, ids in sorted(by_tick.items()) if len(ids) == 1]
    acquisition_set = {(int(d['session']), int(d['generation'])) for d in acquired}
    return dict(draws=len(draws), acquired=len(acquired), unique_ticks=len(by_tick),
                mixed_generation_ticks=sum(len(ids)>1 for ids in by_tick.values()),
                repeated_ticks=sum(a==b for a,b in zip(frames, frames[1:])),
                backwards_generations=sum(a[0]==b[0] and a[1]>b[1] for a,b in zip(frames,frames[1:])),
                draws_without_acquisition=sum((int(d['session']),int(d['generation'])) not in acquisition_set for d in draws),
                acquisitions_without_broker_offer=sum(int(d['generation']) not in offered for d in acquired) if offered else None,
                acquired_without_completed_pin=sum(int(d['generation']) not in completed for d in acquired) if completed else None,
                fatal_proxy_lines=sum('FATAL' in l for l in text.splitlines()),
                mesa_pool_exhaustion_reports=text.count('ZC_MESA_POOL_EXHAUSTED'),
                source_summaries=list(rows(obs,'[splitcast-zero] summary ')),
                broker_summaries=list(rows(proxy,'ZC_BROKER ')),
                warning='Repeat counts are OBS source ticks, not encoded frame counts; no pool-exhaustion reports is meaningful only with instrumented Mesa and trace enabled.')


def decode(path):
    data=json.loads(subprocess.check_output(['ffprobe','-v','error','-select_streams','v:0','-show_streams','-show_frames','-show_entries','stream=codec_name,width,height,avg_frame_rate:frame=best_effort_timestamp_time','-of','json',path]))
    frames=data.get('frames',[])
    pts=[float(f['best_effort_timestamp_time']) for f in frames if 'best_effort_timestamp_time' in f]
    dark=[]; count=0; size=160*90
    with subprocess.Popen(['ffmpeg','-nostdin','-v','error','-xerror','-i',path,'-map','0:v:0','-vf','scale=160:90:flags=area,format=gray','-fps_mode','passthrough','-f','rawvideo','-'],stdout=subprocess.PIPE) as p:
        while buf := p.stdout.read(size):
            if len(buf) != size:
                raise ValueError('partial decoded frame')
            if max(buf)<=8: dark.append(count)
            count+=1
        if p.wait(): raise ValueError('FFmpeg decode failed')
    gaps=[(b-a)*1000 for a,b in zip(pts,pts[1:])]
    return dict(decoded_frames=count,ffprobe_frames=len(frames),frames_with_pts=len(pts),stream=data.get('streams'),
                near_black_indices=dark,near_black_count=len(dark),
                nonincreasing_pts=sum(g<=0 for g in gaps),decoded_pts_gap_ms=stats(gaps),
                warning='Near-black is a content detector, not proof of capture miss.')


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('proxy_log');p.add_argument('obs_log');p.add_argument('recording',nargs='?')
    a=p.parse_args()
    s=join(a.proxy_log,a.obs_log)
    result={'source_evidence':s,'decoded_output':decode(a.recording) if a.recording else None,
            'acceptance':'OPEN: physical gameplay, source/encoded mapping, scanout, GPU and A/V evidence required.'}
    print(json.dumps(result,indent=2))
    if not s['draws'] or s['fatal_proxy_lines'] or s['mixed_generation_ticks'] or s['backwards_generations'] or s['draws_without_acquisition'] or s['acquisitions_without_broker_offer']:
        return 2
    return 0

if __name__=='__main__':
    raise SystemExit(main())
