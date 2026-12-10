"""Measure installed artifacts and cold-process (warm filesystem) CLI startup."""
import argparse
import json
import math
from pathlib import Path
import re
import shutil
import statistics
import subprocess
import time

ROOT = Path(__file__).resolve().parent.parent


def size_bytes(paths):
    seen = set()
    total = 0
    for root in paths:
        files = root.rglob('*') if root.is_dir() else [root]
        for path in files:
            if path.is_symlink() or not path.is_file():
                continue
            st = path.stat()
            key = (st.st_dev, st.st_ino)
            if key not in seen:
                seen.add(key)
                total += st.st_size
    return total


def size_scope(name, binary):
    if name == 'pi':
        return [ROOT / 'pi/node_modules']
    # For npm installations, include sibling dependencies in node_modules.
    for parent in binary.parents:
        if parent.name == 'node_modules':
            return [parent]
    # Codex ships executable companions alongside its main executable.
    if name == 'codex' and (binary.parent / 'codex-exec-server').exists():
        return [binary.parent]
    return [binary] + [p for p in (binary.parent / 'resources',) if p.is_dir()]


def measure(name, command):
    if not command:
        return {'tool': name, 'error': 'not installed'}
    binary = Path(command).resolve()
    scope = size_scope(name, binary)
    # Store portable artifact names. Never export installation or home paths.
    base = ROOT.parent if binary.is_relative_to(ROOT.parent) else scope[0].parent
    row = {'tool': name, 'binary': str(binary.relative_to(base)),
           'size_scope': [str(path.relative_to(base)) for path in scope],
           'size_bytes': size_bytes(scope), 'warmups': 3, 'samples': 20}
    times, rss = [], []
    try:
        for i in range(23):
            start = time.perf_counter()
            result = subprocess.run(['/usr/bin/time', '-l', str(binary), '--version'],
                                    capture_output=True, text=True, timeout=60, cwd=ROOT)
            elapsed = time.perf_counter() - start
            if result.returncode:
                raise RuntimeError(result.stderr.strip() or f'exit {result.returncode}')
            if i == 0:
                row['version'] = result.stdout.strip().replace('\n', ' ')
            if i >= 3:
                times.append(elapsed)
                match = re.search(r'(\d+)\s+maximum resident set size', result.stderr)
                if match:
                    rss.append(int(match[1]))  # macOS reports bytes.
        row.update(median_wall_s=statistics.median(times),
                   p90_wall_s=sorted(times)[math.ceil(.9 * len(times)) - 1],
                   peak_rss_bytes=max(rss) if len(rss) == 20 else None,
                   wall_samples_s=times, rss_samples_bytes=rss)
    except (OSError, subprocess.TimeoutExpired, RuntimeError) as exc:
        row['error'] = str(exc)
    return row


def table(rows):
    def mib(value):
        return '—' if value is None else f'{value / 2**20:.2f}'
    def ms(value):
        return '—' if value is None else f'{value * 1000:.1f}'
    lines = ['| Tool | Version | Installed MiB | Median ms | P90 ms | Peak RSS MiB |',
             '|---|---|---:|---:|---:|---:|']
    for r in rows:
        version = r.get('version', r.get('error', '—')).replace('|', '\\|').replace('\n', ' ')
        lines.append(f"| {r['tool']} | {version} | {mib(r.get('size_bytes'))} | "
                     f"{ms(r.get('median_wall_s'))} | {ms(r.get('p90_wall_s'))} | {mib(r.get('peak_rss_bytes'))} |")
    return '\n'.join(lines)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--harn-only", action="store_true", help="retain the recorded peer samples")
    args = parser.parse_args()
    commands = {'harn': ROOT.parent / 'target/release/harn', 'codex': shutil.which('codex'),
                'claude': shutil.which('claude'), 'opencode': shutil.which('opencode'),
                'pi': ROOT / 'pi/node_modules/.bin/pi'}
    output = ROOT / "footprint.json"
    previous = json.loads(output.read_text()) if args.harn_only and output.exists() else []
    rows = []
    for name, binary in commands.items():
        if args.harn_only and name != "harn":
            rows.extend(row for row in previous if row["tool"] == name)
            continue
        print(f'Measuring {name}...', flush=True)
        rows.append(measure(name, binary))
    if any('error' in row for row in rows):
        raise SystemExit([row for row in rows if 'error' in row])
    output.write_text(json.dumps(rows, indent=2) + '\n')
    markdown = table(rows)
    (ROOT / 'footprint.md').write_text(markdown + '\n')
    print(markdown)
