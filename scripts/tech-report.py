"""Summarize a VODKA interval. Inputs are local, no game files are written.
Usage: python scripts/tech-report.py launcher.log [--from-sec 70 --seconds 60]
Optional: --cpu cpu.jsonl, --plots plots.psv, --compare-png before.png after.png
"""
import argparse
import datetime
import json
import math
from collections import defaultdict
from pathlib import Path
import re
import statistics


def percentile(items, p):
    ordered = sorted(items)
    if not ordered:
        return None
    pos = (len(ordered)-1)*p
    low = math.floor(pos)
    return round(ordered[low] + (ordered[math.ceil(pos)]-ordered[low])*(pos-low), 3)


def stats(items):
    return dict(count=len(items), median=percentile(items, .5), p95=percentile(items, .95),
                p99=percentile(items, .99), max=max(items) if items else None)


def cpu_summary(samples, start, end):
    previous = None
    cores = defaultdict(list)
    total = defaultdict(float)
    duration = 0
    for line in samples:
        sample = json.loads(line)
        if start <= sample['t'] <= end and previous and previous['t'] >= start and sample['t'] > previous['t']:
            for i, percent in enumerate(sample['cpu']):
                cores[i].append(percent)
            duration += sample['t'] - previous['t']
            for tid, (name, t) in sample['threads'].items():
                if tid in previous['threads']:
                    total[(tid, name)] += max(0, t - previous['threads'][tid][1])
        previous = sample
    return dict(core_mean_pct=[round(statistics.mean(v), 1) for v in cores.values()],
                thread_pct_of_one_core=[(tid, name, round(100*t/duration, 1))
                                        for (tid, name), t in sorted(total.items(), key=lambda x: -x[1])[:24]])


def analyze(lines, start, end, report_frames=None):
    origin = None
    fields = defaultdict(list)
    working = defaultdict(list)
    pools = defaultdict(list)
    inventory = defaultdict(lambda: defaultdict(list))
    workers = defaultdict(lambda: dict(jobs=0, busy_us=0))
    counts = defaultdict(int)
    top = {}
    stalls, waits, frames, elapsed = [], [], 0, 0
    execute_ms, execute_frames = 0.0, 0
    wait_frames = []
    timestamps = re.compile(r'(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d+)?)Z')
    for line in lines:
        match = timestamps.search(line)
        if not match:
            continue
        t = datetime.datetime.fromisoformat(match[1])
        if origin is None:
            origin = t
        if not start <= (t - origin).total_seconds() <= end:
            continue
        kv = dict(re.findall(r'(\w+)=([^ ,\n]+)', line))
        if 'times between presents over' in line:
            m = re.search(r'over (\d+) frames: .*?median ([\d.]+), 95th percentile ([\d.]+), 99th ([\d.]+).*?total interval (\d+) us', line)
            if m:
                frames += int(m[1])
                elapsed += int(m[5])
                for k, v in zip(['median_ms', 'p95_ms', 'p99_ms'], m.groups()[1:4]):
                    fields[k].append(float(v))
        elif 'card memory summary' in line:
            for k in ('card_mb', 'free_in_layer_heaps_mb', 'budget_mb', 'target_mb', 'heaps_mb',
                      'taken_mb', 'kept_mb', 'moved_mb', 'level', 'stream_reserve_mb', 'stream_growth_mb'):
                if k in kv:
                    fields[k].append(int(kv[k]))
            for pool, mb in re.findall(r'([A-Z][A-Za-z]+) (\d+)', line.partition('pools=')[2]):
                pools[pool].append(int(mb))
        elif 'resource working set' in line:
            working[kv['pool']].append({k:round(int(kv[k])/2**20, 1) for k in ('allocated','tracked','read','srv')})
        elif 'texture inventory' in line:
            for k in ('single', 'writable', 'chain', 'bc', 'coarse_views'):
                inventory[kv['pool']][k].append(int(kv[k]) / 2**20)
        elif 'BC texture mappings' in line:
            counts['bc'] += int(kv['bc'])
            counts['expanded'] += int(kv['expanded'])
        elif 'list translation' in line and 'busy_us' in kv:
            worker = workers[kv['worker']]
            for k in worker:
                worker[k] += int(kv[k])
        elif 'redundant work skipped' in line:
            for k in ('table_words', 'empty_commands'):
                counts[k] += int(kv[k])
        elif 'retiring idle read-only card mirrors' in line:
            counts['retired_mirrors'] += int(kv['count'])
            counts['retired_bytes'] += int(kv['bytes'])
        elif 'resource top 50' in line:
            top[kv['id']] = kv
        elif 'heapfeed writer waits' in line:
            waits.append([int(kv[k]) for k in ('count','total_us','max_us')])
            # Older captures did not include the reporting cadence. The
            # 300-frame resource lookback is independent of this interval.
            wait_frames.append(int(kv.get('interval_frames', report_frames or 0)))
        elif "the title's frame in the layer" in line:
            # This is the entire queue call including translation. Tracy's
            # exclusive zone count is only the work outside child zones.
            m = re.search(r'per frame over (\d+) frames: .*?ExecuteCommandLists ([\d.]+) ', line)
            if m:
                n = int(m[1])
                execute_ms += n * float(m[2])
                execute_frames += n
        elif 'stall on draw/dispatch' in line and 'ms' in kv:
            stalls.append(float(kv['ms']))
        elif 'ms/frame (' in line:
            m = re.search(r'([\d.]+) ms preparing', line)
            if m:
                fields['preparing_ms'].append(float(m[1]))
    wait_total = sum(w[1] for w in waits)
    covered = sum(wait_frames) if wait_frames and min(wait_frames) > 0 else None
    return dict(frames=frames, fps=round(frames*1e6/elapsed, 2) if elapsed else None,
                execute=dict(frames=execute_frames,
                             ms_per_frame=round(execute_ms/execute_frames, 3) if execute_frames else None),
                window_medians={k:statistics.median(v) for k,v in fields.items()},
                pool_mb={k:statistics.median(v) for k,v in pools.items()},
                working_mb={pool:{k:statistics.median(x[k] for x in values) for k in values[0]} for pool,values in working.items()},
                inventory_mb={name: {k: round(statistics.median(v), 2) for k, v in items.items()}
                              for name, items in inventory.items()},
                translator_windows=workers, totals=counts,
                stalls_ms=stats(stalls),
                writer_waits=dict(samples=len(waits), count=sum(w[0] for w in waits), total_us=wait_total,
                                  frames=covered, us_per_frame=round(wait_total/covered, 3) if covered else None,
                                  max_us=max((w[2] for w in waits), default=0)),
                largest=sorted(top.values(),key=lambda r:-int(r['bytes']))[:50])


def compare(paths):
    from PIL import Image, ImageChops
    with Image.open(paths[0]) as a, Image.open(paths[1]) as b:
        if a.size != b.size:
            raise ValueError('Different screenshot sizes')
        diff = ImageChops.difference(a.convert('RGB'), b.convert('RGB'))
        count = a.width * a.height
        error = sum((i%256)*n for i,n in enumerate(diff.histogram()))
        r,g,b = diff.split()
        hist = ImageChops.lighter(r, ImageChops.lighter(g,b)).histogram()
        return dict(rgb_mae=round(error/(count*3),5), changed_pixels=count-hist[0], pixels=count,
                    over_8=sum(hist[9:]), max_delta=max(i for i,n in enumerate(hist) if n))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('log',type=Path)
    parser.add_argument('--from-sec',type=float,default=0)
    parser.add_argument('--seconds',type=float,default=math.inf)
    parser.add_argument('--cpu',type=Path)
    parser.add_argument('--plots',type=Path)
    parser.add_argument('--report-frames',type=int,
                        help='LARP_RESOURCE_REPORT_FRAMES for older logs without interval_frames')
    parser.add_argument('--compare-png',nargs=2,type=Path)
    args = parser.parse_args()
    start, end = args.from_sec, args.from_sec + args.seconds
    with args.log.open(encoding='utf-8-sig',errors='replace') as f:
        report = analyze(f, start, end, args.report_frames)
    if args.cpu:
        with args.cpu.open() as f:
            report.update(cpu_summary(f, start, end))
    if args.plots:
        with args.plots.open(encoding='utf-8-sig') as f:
            values = [float(row.rsplit('|', 1)[-1]) for row in f if row.startswith('frame ms|')]
        report['tracy_frame_ms'] = stats(values)
        if values and sum(values)>0:
            report['tracy_fps'] = round(1000*len(values)/sum(values), 2)
    if args.compare_png:
        report['pixels'] = compare(args.compare_png)
    print(json.dumps(report,indent=2))
