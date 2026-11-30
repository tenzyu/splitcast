#!/usr/bin/env python3
"""Local trial evidence: source draw/lease identity and independent decoded output.
Never infer frame-to-encoded-PTS mapping or physical performance from these data.
"""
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


def identity(r):
    return (int(r.get('session', 0)),) + tuple(int(r[k]) for k in ('generation', 'dev', 'inode', 'commit_ns'))


def diff_ms(values):
    return [(b-a)/1e6 for a,b in zip(values,values[1:])]


def dispatch(proxy, obs):
    commits = list(rows(proxy, 'ZC_COMMIT_DISPATCH '))
    releases = list(rows(proxy, 'ZC_RELEASE_DISPATCH '))
    broker_misses = list(rows(proxy, 'ZC_MISS '))
    obs_misses = list(rows(obs, '[splitcast-zero] miss '))
    by_tick = collections.defaultdict(set)
    for row in rows(obs, '[splitcast-zero] draw '):
        by_tick[int(row['tick_ns'])].add('draw')
    for row in obs_misses:
        by_tick[int(row['tick_ns'])].add('miss')
    def delta(records, a, b):
        return stats([(int(r[b])-int(r[a]))/1e6 for r in records])
    return {
        'commit_dispatch_count': len(commits),
        'commit_before_send_ms': delta(commits, 'observed_ns', 'before_send_ns'),
        'commit_send_call_ms': delta(commits, 'before_send_ns', 'send_return_ns'),
        'release_dispatch_count': len(releases),
        'release_before_send_ms': delta(releases, 'received_ns', 'before_send_ns'),
        'release_send_call_ms': delta(releases, 'before_send_ns', 'send_return_ns'),
        'broker_misses': dict(collections.Counter(r['reason'] for r in broker_misses)),
        'obs_misses': dict(collections.Counter(r['reason'] for r in obs_misses)),
        'ticks_with_draw_and_miss': sum(x == {'draw', 'miss'} for x in by_tick.values()),
        'ticks_with_only_logged_miss': sum(x == {'miss'} for x in by_tick.values()),
        'warning': 'Dispatch send return is not socket flush or KMS presentation; miss counts are render attempts, not encoded black frames.'}


def join(proxy, obs):
    leases = list(rows(proxy, 'ZC_LEASE '))
    draws = list(rows(obs, '[splitcast-zero] draw '))
    success = collections.Counter(identity(x) for x in leases if x['result']=='1')
    read = collections.Counter(identity(x) for x in draws)
    ticks = collections.Counter(int(x['tick_ns']) for x in draws)
    tick_frames = collections.defaultdict(set)
    for x in draws:
        tick_frames[int(x['tick_ns'])].add(identity(x))
    release_rows = list(rows(proxy, 'ZC_RELEASE '))
    requests = [int(x['request_ns']) for x in draws]
    commits = [int(x['commit_ns']) for x in draws]
    admissions = [int(x['admission_ns']) for x in draws]
    return {
        'dispatch': dispatch(proxy, obs),
        'draws': len(draws), 'successful_fenced_leases': sum(success.values()),
        'cancelled_leases': sum(x['result']=='0' for x in leases),
        'unique_draw_identities': len(read),
        'draw_without_matching_successful_lease': sum((read-success).values()),
        'successful_lease_without_draw_log': sum((success-read).values()),
        'duplicate_draw_identities': sum(n-1 for n in read.values()),
        'unique_obs_tick_ids': len(ticks), 'repeated_tick_draws': sum(n-1 for n in ticks.values()),
        'mixed_generation_ticks': sum(len(ids)>1 for ids in tick_frames.values()),
        'nonincreasing_source_commit_observations': sum(b<=a for a,b in zip(commits,commits[1:])),
        'source_commit_observation_gaps_ms':stats(diff_ms(commits)),
        'admission_gaps_ms':stats(diff_ms(admissions)),
        'commit_observation_to_admission_ms':stats([(a-c)/1e6 for a,c in zip(admissions,commits)]),
        'render_request_to_fence_submit_ms':stats([(int(x['fence_submit_ns'])-r)/1e6 for x,r in zip(draws,requests)]),
        'release_gate_ms':stats([float(x['release_gate_ms']) for x in (release_rows or leases) if 'release_gate_ms' in x]),
        'lease_to_gate_completion_ms':stats([float(x['lease_ms']) for x in leases]),
        'fatal_proxy_lines':sum('FATAL' in l for l in pathlib.Path(proxy).read_text(errors='replace').splitlines()),
        'source_summaries':list(rows(obs,'[splitcast-zero] summary ')),
        'broker_summaries':list(rows(proxy,'ZC_BROKER ')),
        'warning':'Commit observations are not producer presentation timestamps; OBS ticks are not decoded-frame identity. Logs include preview/filter renders. Do not infer physical acceptance.'}


def decode(path):
    subprocess.run(['ffmpeg','-nostdin','-v','error','-xerror','-i',path,'-map','0:v:0','-f','null','-'],check=True)
    data=json.loads(subprocess.check_output(['ffprobe','-v','error','-select_streams','v:0','-show_streams','-show_frames','-show_entries','stream=codec_name,width,height,avg_frame_rate:frame=best_effort_timestamp_time','-of','json',path]))
    frames=data.get('frames',[])
    pts=[float(f['best_effort_timestamp_time']) for f in frames if 'best_effort_timestamp_time' in f]
    return dict(decoded_frames=len(frames),frames_with_pts=len(pts),stream=data.get('streams'),
                nonincreasing_pts=sum(b<=a for a,b in zip(pts,pts[1:])),
                decoded_pts_gap_ms=stats([(b-a)*1000 for a,b in zip(pts,pts[1:])]))


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('proxy_log');p.add_argument('obs_log');p.add_argument('recording', nargs='?', help='omit to inspect existing logs without decoding')
    a=p.parse_args()
    result={'source_evidence':join(a.proxy_log,a.obs_log),'decoded_output':decode(a.recording) if a.recording else None,
            'acceptance':'OPEN: no encoded frame to source content proof, Phase4ms comparison, gameplay, resource, scanout or physical A/V evidence.'}
    print(json.dumps(result,indent=2))
    s=result['source_evidence']
    if not s['draws'] or s['fatal_proxy_lines'] or s['draw_without_matching_successful_lease'] or s['successful_lease_without_draw_log'] or s['mixed_generation_ticks'] or (a.recording and not result['decoded_output']['decoded_frames']):
        return 2
    return 0

if __name__=='__main__':
    raise SystemExit(main())
