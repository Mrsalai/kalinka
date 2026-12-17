# ab_stats.py <log> [seconds=180]: the last <seconds> of a run: presents/s, frame ms, graphics-queue
# time and its gaps per frame (LARP_CARD_TIMES), GPU power / clock / load (the -ohm.csv beside it).
import re, sys, csv, statistics as st, datetime as dt
log = sys.argv[1]
secs = int(sys.argv[2]) if len(sys.argv) > 2 else 180
L = open(log, encoding='utf-8', errors='replace').read().splitlines()
def ts(l):
    try:
        return dt.datetime.fromisoformat(l[:26].rstrip('Z'))
    except Exception:
        return None
end = None
for l in reversed(L):
    if 'XeSS frame generation:' in l or 'cardzones' in l:
        end = ts(l); break
start = end - dt.timedelta(seconds=secs)
pres, gq, gap, unsent, notbegun, comp = [], [], [], [], [], []
ft50, ft95, ft99, ftmax, over50 = [], [], [], [], []
for l in L:
    t = ts(l)
    if not t or t < start or t > end:
        continue
    m = re.search(r'XeSS frame generation: ([\d.]+) presents a second', l)
    if m:
        pres.append(float(m.group(1)))
        o = re.search(r'(\d+) over 50 ms', l)
        over50.append(int(o.group(1)) if o else 0)
    m = re.search(r'times between presents over \d+ frames: .*?median ([\d.]+), 95th percentile ([\d.]+), 99th ([\d.]+), longest ([\d.]+)', l)
    if m:
        ft50.append(float(m.group(1))); ft95.append(float(m.group(2))); ft99.append(float(m.group(3))); ftmax.append(float(m.group(4)))
    m = re.search(r"card's time by what ran .*?over (\d+) frames: graphics queue ([\d.]+) ms in \d+ kinds, compute queue ([\d.]+) ms", l)
    if m:
        gq.append(float(m.group(2))); comp.append(float(m.group(3)))
        g = re.search(r'[;:] between lists ([\d.]+) \(', l)
        gap.append(float(g.group(1)) if g else 0.0)
        u = re.search(r'[;:] between lists: a submission not yet sent ([\d.]+) \(', l)
        unsent.append(float(u.group(1)) if u else 0.0)
        nb = re.search(r'[;:] between lists: a submission sent and not begun ([\d.]+) \(', l)
        notbegun.append(float(nb.group(1)) if nb else 0.0)
def med(x):
    return st.median(x) if x else float('nan')
# power: ohm csv timestamps are local with offset
pw, clk, load = [], [], []
try:
    oh = log.replace('.log', '-ohm.csv')
    s_utc, e_utc = start.replace(tzinfo=dt.timezone.utc), end.replace(tzinfo=dt.timezone.utc)
    for r in csv.reader(open(oh, encoding='utf-8', errors='replace')):
        if len(r) < 4 or 'RX 6800' not in r[1]:
            continue
        try:
            t = dt.datetime.fromisoformat(r[0][:26] + r[0][-6:]).astimezone(dt.timezone.utc)
        except Exception:
            continue
        if not (s_utc <= t <= e_utc):
            continue
        if r[1].endswith('GPU Package') and r[2] == 'Power': pw.append(float(r[3]))
        if r[1].endswith('GPU Core') and r[2] == 'Clock': clk.append(float(r[3]))
        if r[1].endswith('GPU Core') and r[2] == 'Load': load.append(float(r[3]))
except FileNotFoundError:
    pass
fps = med(pres)
print(f"{log.split(chr(92))[-1].split('/')[-1]}: last {secs}s fps(presents) med {fps:.1f} min {min(pres) if pres else 0:.1f} | "
      f"gfx queue {med(gq):.1f} ms/f, gaps {med(gap):.2f} (unsent {med(unsent):.2f}, not begun {med(notbegun):.2f}), compute {med(comp):.1f} | "
      f"frame ms p50 {med(ft50):.1f} p95 {med(ft95):.1f} p99 {med(ft99):.1f} (worst 5 s window p99 {max(ft99) if ft99 else 0:.1f}, longest {max(ftmax) if ftmax else 0:.0f}), >50 ms {60*sum(over50)/secs:.1f}/min | "
      f"GPU {med(pw):.0f} W, {med(clk):.0f} MHz, load {med(load):.0f}%  (n={len(pres)}/{len(gq)}/{len(pw)})")
