#!/usr/bin/env python3
"""Build resident NTC chains from a snapshot of deferred BC1 mip jobs.

Jobs remain available for later runs, including when more mip levels arrive.
A changed mip or an ambiguous duplicate prevents a mixed-version chain.
"""
import argparse
import contextlib
import hashlib
import json
import os
import re
import struct
import subprocess
import sys
import tempfile
import threading
import time
from collections import Counter, defaultdict, deque
from concurrent.futures import ThreadPoolExecutor, wait, FIRST_COMPLETED
from pathlib import Path

JOB = re.compile(r'([0-9a-f]{8})_(\d+)_(\d+)x(\d+)(?:_f([23457]))?_mip(\d+)_([0-9a-f]{64})\.job')


def saves_enough(source_bytes, stored_bytes, minimum_kib):
    saved = source_bytes - stored_bytes
    return saved > 0 and saved >= minimum_kib * 1024


def game_running():
    try:
        import psutil
        return any((p.info.get('name') or '').lower() in ('vodka.exe', 'game_scarlett_master.exe')
                   for p in psutil.process_iter(['name']))
    except (ImportError, OSError):
        return True


def startup_progress(queried, total, checked, converted):
    path = os.environ.get('VODKA_NTC_STARTUP_PROGRESS')
    if not path:
        return
    target = Path(path)
    temp = target.with_suffix('.tmp')
    try:
        temp.write_text(f'{queried} {total} {checked} {converted}\n')
        os.replace(temp, target)
    except OSError:
        pass


@contextlib.contextmanager
def encoder_lock(output):
    """Serialize cache writers across the game and a manual full pass."""
    path = output / '.ntc-encoder.lock'
    with path.open('a+b') as lock:
        if lock.tell() == 0:
            lock.write(b'\0')
            lock.flush()
        deadline = float(os.environ.get('VODKA_NTC_STARTUP_DEADLINE', '0'))
        while True:
            try:
                lock.seek(0)
                if os.name == 'nt':
                    import msvcrt
                    msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
                else:
                    import fcntl
                    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                break
            except OSError:
                if deadline and time.time() >= deadline:
                    raise TimeoutError('NTC startup limit reached while waiting for encoder')
                time.sleep(0.5)
        try:
            yield
        finally:
            lock.seek(0)
            if os.name == 'nt':
                msvcrt.locking(lock.fileno(), msvcrt.LK_UNLCK, 1)
            else:
                fcntl.flock(lock, fcntl.LOCK_UN)


def groups(paths):
    result = defaultdict(lambda: defaultdict(list))
    for path in paths:
        match = JOB.fullmatch(path.name)
        if not match:
            continue
        asset, index, width, height, fmt, level, _ = match.groups()
        width, height, level = int(width), int(height), int(level)
        if not (1 <= width <= 16384 and 1 <= height <= 16384 and level < 16):
            continue
        result[(asset, int(index), width, height, int(fmt or 1))][level].append(path)
    return result


class StartupMemo:
    """Remember completed checks without treating stale files as cache hits."""
    def __init__(self, args):
        self.path = args.output / ('.startup-check-' + args.game_build + '.json')
        self.settings = [args.game_build, args.steps, args.bpp, args.min_savings_kib]
        try:
            data = json.loads(self.path.read_text(encoding='utf-8'))
            self.entries = data if isinstance(data, dict) else {}
        except (OSError, ValueError):
            self.entries = {}
        self.dirty = 0
        self.lock = threading.RLock()

    @staticmethod
    def signature(paths):
        values = []
        for path in paths:
            try:
                stat = path.stat()
                values.append([path.name, stat.st_size, stat.st_mtime_ns])
            except FileNotFoundError:
                values.append([path.name, None, None])
        return values

    def inputs(self, levels, ordered):
        paths = []
        for level in ordered:
            path = levels[level][0]
            paths.extend((path, path.with_suffix('.raw')))
        return [self.settings, self.signature(paths)]

    def hit(self, key, inputs):
        with self.lock:
            entry = self.entries.get(':'.join(map(str, key)))
        if not isinstance(entry, dict) or entry.get('inputs') != inputs:
            return False
        artifacts = entry.get('artifacts')
        if not isinstance(artifacts, list) or not artifacts:
            return False
        try:
            paths = [self.path.parent / item[0] for item in artifacts]
            return all(path.parent == self.path.parent for path in paths) and self.signature(paths) == artifacts and all(item[1] is not None for item in artifacts)
        except (TypeError, IndexError):
            return False

    def remember(self, key, inputs, paths):
        with self.lock:
            self.entries[':'.join(map(str, key))] = {'inputs': inputs, 'artifacts': self.signature(paths)}
            self.dirty += 1
            if self.dirty >= 64:
                self.flush()

    def flush(self):
        with self.lock:
            if not self.dirty:
                return
            temporary = self.path.with_suffix('.tmp')
            try:
                temporary.write_text(json.dumps(self.entries, separators=(',', ':')), encoding='utf-8')
                os.replace(temporary, self.path)
                self.dirty = 0
            except OSError:
                pass


def build_group(key, levels, args, memo=None):
    asset, index, width, height, fmt = key
    ordered = sorted(levels)
    if not ordered or ordered != list(range(ordered[0], ordered[-1] + 1)):
        return 'incomplete'
    if any(len(levels[level]) != 1 for level in ordered):
        return 'ambiguous'
    inputs = memo.inputs(levels, ordered) if memo else None
    if memo and memo.hit(key, inputs):
        return 'existing'
    digest = hashlib.sha256()
    sources = []
    raw_hashes = []
    for level in ordered:
        raw = levels[level][0].read_bytes()
        w, h = max(1, width >> level), max(1, height >> level)
        block_bytes = 8 if fmt in (1, 4) else 16
        if len(raw) != 8 + ((w + 3) // 4) * ((h + 3) // 4) * block_bytes or raw[:8] != struct.pack('<II', w, h):
            return 'invalid'
        digest.update(struct.pack('<I', level))
        digest.update(raw)
        sources.append(raw[8:])
        sidecar = levels[level][0].with_suffix('.raw')
        raw_hashes.append(sidecar.read_bytes() if sidecar.exists() else b'')
    # A fingerprinted chain has a distinct cache identity from legacy entries.
    fingerprinted = all(len(value) == 32 for value in raw_hashes)
    if fmt != 1 and not fingerprinted:
        return 'incomplete'
    if fingerprinted:
        digest.update(b'raw-fingerprints-v2')
        for value in raw_hashes:
            digest.update(value)
    # Include encoder settings so changes do not silently reuse an older result.
    digest.update(f'{args.game_build}:{args.steps}:{args.bpp}'.encode())
    suffix = '' if fmt == 1 else f'_f{fmt}'
    name = f'{asset}_{index}_{width}x{height}{suffix}_{digest.hexdigest()}'
    output = args.output / (name + '.ntc')
    skip = args.output / (name + f'.min{args.min_savings_kib}kib.skip')
    if output.exists() and Path(str(output) + '.vni').exists():
        metadata = [Path(str(output) + suffix) for suffix in ('.json', '.vni')]
        cached_bytes = output.stat().st_size + sum(path.stat().st_size for path in metadata if path.exists())
        if memo:
            memo.remember(key, inputs, [output, metadata[1]] + ([metadata[0]] if metadata[0].exists() else []))
        return 'existing' if saves_enough(sum(map(len, sources)), cached_bytes, args.min_savings_kib) else 'skipped'
    if skip.exists():
        if memo: memo.remember(key, inputs, [skip])
        return 'existing'
    # An earlier pass already rejected these because they saved no bytes;
    # they cannot satisfy any non-negative minimum either.
    if (args.output / (name + '.skip')).exists():
        if memo: memo.remember(key, inputs, [args.output / (name + '.skip')])
        return 'existing'
    with tempfile.TemporaryDirectory(prefix='vodka-ntc-batch-', dir=args.output) as tmp:
        work = Path(tmp)
        mips = work / 'mips'
        mips.mkdir()
        for level, data in zip(ordered, sources):
            (mips / f'mip-{level:02}.bc{fmt}').write_bytes(data)
        generated = work / 'chain.ntc'
        cmd = [sys.executable, str(args.helper), str(mips), str(generated), '--width', str(width),
               '--height', str(height), '--cli', str(args.cli), '--asset', f'{asset}:{index}',
               '--game-build', args.game_build, '--steps', str(args.steps), '--bpp', str(args.bpp), '--format', f'bc{fmt}']
        if fingerprinted:
            fingerprints = work / 'raw-hashes.bin'
            fingerprints.write_bytes(b''.join(raw_hashes))
            cmd += ['--raw-hashes', str(fingerprints)]
        env = os.environ.copy()
        env['VODKA_NTC_CONTROLLER_PID'] = str(os.getpid())
        # The child checks this controller and the startup deadline while its
        # encoder runs. Killing this batch therefore stops the GPU child too.
        subprocess.run(cmd, check=True, stdout=subprocess.DEVNULL, env=env)
        metadata = [Path(str(generated) + suffix) for suffix in ('.json', '.vni')]
        stored_bytes = generated.stat().st_size + sum(path.stat().st_size for path in metadata if path.exists())
        if not saves_enough(sum(map(len, sources)), stored_bytes, args.min_savings_kib):
            skip.write_text(f'NTC chain saves less than {args.min_savings_kib} KiB after metadata.\n')
            if memo: memo.remember(key, inputs, [skip])
            return 'skipped'
        # Publish metadata last: a catalog scan cannot consume partial output.
        os.replace(generated, output)
        os.replace(Path(str(generated) + '.json'), Path(str(output) + '.json'))
        os.replace(Path(str(generated) + '.vni'), Path(str(output) + '.vni'))
        if memo: memo.remember(key, inputs, [output, Path(str(output) + '.json'), Path(str(output) + '.vni')])
    return 'created'


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--helper', type=Path, required=True)
    parser.add_argument('--cli', type=Path, required=True)
    parser.add_argument('--game-build', required=True)
    parser.add_argument('--steps', type=int, default=100)
    parser.add_argument('--bpp', type=float, default=2)
    parser.add_argument('--min-savings-kib', type=int, default=int(os.environ.get('VODKA_NTC_MIN_SAVINGS_KIB', '8')),
                        help='minimum file saving per chain after metadata (default: 8 KiB)')
    parser.add_argument('--limit', type=int, default=int(os.environ.get('VODKA_NTC_BATCH_LIMIT', '4')),
                        help='maximum new encodes per launch (default: 4)')
    parser.add_argument('--startup-pending', type=Path,
                        help='scan recorded jobs in journal order before entering the world')
    parser.add_argument('--workers', type=int, default=1,
                        help='parallel encoders for an offline full pass (default: 1)')
    args = parser.parse_args()
    if not re.fullmatch(r'[0-9a-f]{64}', args.game_build) or args.steps <= 0 or args.bpp <= 0 or args.limit < 0 or args.min_savings_kib < 0 or not 1 <= args.workers <= 32:
        parser.error('invalid game build or encoder settings')
    args.output.mkdir(parents=True, exist_ok=True)
    if os.environ.get('VODKA_NTC_FULL_PASS') == '1':
        # Keep monitoring and gating the encoder even if the game exits.
        os.environ['VODKA_NTC_PARENT_PID'] = str(os.getpid())
    with encoder_lock(args.output):
        return run_jobs(args)


def run_jobs(args):
    # stdin is an immutable list captured before the current run's writer starts.
    if args.startup_pending:
        journal = args.startup_pending / 'queue.txt'
        order = {}
        if journal.exists():
            for line in journal.read_text().splitlines():
                parts = line.split(':')
                if len(parts) in (4, 5):
                    try:
                        order.setdefault((parts[0], int(parts[1]), int(parts[2]), int(parts[3]), int(parts[4]) if len(parts) == 5 else 1), len(order))
                    except ValueError:
                        continue
        # Scan the complete recorded queue, then prioritize its oldest assets.
        paths = list(args.startup_pending.glob('*.job'))
        grouped = groups(paths)
        work = sorted(grouped.items(), key=lambda item: order.get(item[0], len(order)))
        startup_progress(len(order), len(work), 0, 0)
        print(f'NTC startup: queried {len(order)} recorded textures; {len(grouped)} have saved mip jobs', flush=True)
    else:
        paths = [Path(line.rstrip('\n')) for line in sys.stdin if line.rstrip('\n')]
        work = groups(paths).items()
    if os.environ.get('VODKA_NTC_FULL_PASS') == '1' and args.workers > 1:
        return parallel_jobs(args, work)
    if args.startup_pending:
        return parallel_startup(args, work, len(order))
    attempted = 0
    checked = 0
    converted = 0
    outcomes = Counter()
    failed = False
    deadline = float(os.environ.get('VODKA_NTC_STARTUP_DEADLINE', '0'))
    memo = StartupMemo(args) if args.startup_pending else None
    last_progress = time.monotonic()
    for key, levels in work:
        if deadline and time.time() >= deadline:
            break
        if attempted >= args.limit:
            break
        try:
            status = build_group(key, levels, args, memo)
            outcomes[status] += 1
            if status in ('created', 'skipped'):
                attempted += 1
            if status == 'created':
                converted += 1
            print(f'{key}: {status}', flush=True)
        except (OSError, subprocess.SubprocessError, ValueError) as error:
            failed = True
            outcomes['failed'] += 1
            attempted += 1
            print(f'{key}: failed: {error}', file=sys.stderr, flush=True)
        checked += 1
        if args.startup_pending and time.monotonic() - last_progress >= 0.25:
            startup_progress(len(order), len(work), checked, converted)
            last_progress = time.monotonic()
    if memo:
        memo.flush()
        startup_progress(len(order), len(work), checked, converted)
    if os.environ.get('VODKA_NTC_FULL_PASS') == '1':
        print(f'NTC full pass finished: {checked} checked, {converted} converted; '
              + ', '.join(f'{name}={count}' for name, count in sorted(outcomes.items())), flush=True)
    return 1 if failed else 0


def parallel_startup(args, work, queried):
    """Use the loading screen for parallel conversion, bounded by its deadline."""
    try:
        workers = max(1, min(32, int(os.environ.get('VODKA_NTC_STARTUP_WORKERS', '24'))))
    except ValueError:
        workers = 24
    deadline = float(os.environ.get('VODKA_NTC_STARTUP_DEADLINE', '0'))
    pending = iter(work)
    active = {}
    memo = StartupMemo(args)
    checked = converted = attempted = 0
    failed = False
    last_progress = time.monotonic()
    exhausted = False
    print(f'NTC startup: up to {workers} parallel workers', flush=True)
    with ThreadPoolExecutor(max_workers=workers, thread_name_prefix='ntc-startup') as pool:
        while active or not exhausted:
            while (not exhausted and len(active) < workers and attempted + len(active) < args.limit
                   and (not deadline or time.time() < deadline)):
                try:
                    key, levels = next(pending)
                except StopIteration:
                    exhausted = True
                    break
                active[pool.submit(build_group, key, levels, args, memo)] = key
            if not active:
                break
            done, _ = wait(active, timeout=0.25, return_when=FIRST_COMPLETED)
            for future in done:
                key = active.pop(future)
                try:
                    status = future.result()
                    if status in ('created', 'skipped'):
                        attempted += 1
                    if status == 'created':
                        converted += 1
                except (OSError, subprocess.SubprocessError, ValueError) as error:
                    failed = True
                    attempted += 1
                    print(f'{key}: failed: {error}', file=sys.stderr, flush=True)
                checked += 1
            if time.monotonic() - last_progress >= 0.25:
                startup_progress(queried, len(work), checked, converted)
                last_progress = time.monotonic()
    memo.flush()
    startup_progress(queried, len(work), checked, converted)
    return 1 if failed else 0


def parallel_jobs(args, work):
    """Fill the GPU with independent jobs; retry failures at lower concurrency."""
    pending = deque((key, levels, 0) for key, levels in work)
    active = {}
    outcomes = Counter()
    checked = converted = 0
    workers = args.workers
    successes = 0
    with ThreadPoolExecutor(max_workers=args.workers, thread_name_prefix='ntc-encoder') as pool:
        while pending or active:
            allowed = min(workers, 1) if game_running() else workers
            while pending and len(active) < allowed and checked + len(active) < args.limit:
                key, levels, attempt = pending.popleft()
                active[pool.submit(build_group, key, levels, args)] = (key, levels, attempt)
            if not active:
                break
            done, _ = wait(active, timeout=1, return_when=FIRST_COMPLETED)
            for future in done:
                key, levels, attempt = active.pop(future)
                try:
                    status = future.result()
                except (OSError, subprocess.SubprocessError, ValueError) as error:
                    if attempt == 0:
                        workers = max(1, workers // 2)
                        successes = 0
                        pending.append((key, levels, 1))
                        print(f'{key}: failed, retrying with at most {workers} workers: {error}', file=sys.stderr, flush=True)
                        continue
                    status = 'failed'
                    print(f'{key}: failed after retry: {error}', file=sys.stderr, flush=True)
                checked += 1
                outcomes[status] += 1
                if status == 'created': converted += 1
                if status == 'created':
                    successes += 1
                    if successes >= 8 and workers < args.workers:
                        workers += 1
                        successes = 0
                        print(f'NTC: increasing concurrency to {workers}', flush=True)
                print(f'{key}: {status}', flush=True)
    print(f'NTC full pass finished: {checked} checked, {converted} converted; '
          + ', '.join(f'{name}={count}' for name, count in sorted(outcomes.items())), flush=True)
    return 1 if outcomes['failed'] else 0


if __name__ == '__main__':
    sys.exit(main())
