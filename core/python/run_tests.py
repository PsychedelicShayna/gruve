#!/usr/bin/env python3
"""Run the Python tests of the given folders, or all: core/python/run_tests.py hear shape

Each test file runs in its own process, several at a time.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import subprocess
import sys
import time

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
# Built or foreign code, and the old whiteboard, which has its own test command.
SKIP = {'archive', 'node_modules', 'target', 'vendor'} | {'engines'}  # The voice picker's tests, until it moves here.


def find(parts):
    for part in parts:
        start = (ROOT / part).resolve()
        for path in [start] if start.is_file() else start.rglob('test_*.py'):
            relative = path.relative_to(ROOT)
            if not SKIP.intersection(relative.parts):
                yield 'gruve.' + '.'.join(relative.with_suffix('').parts)


def run(name):
    env = dict(os.environ)
    env['PYTHONPATH'] = os.pathsep.join(filter(None, [str(HERE), env.get('PYTHONPATH')]))
    began = time.monotonic()
    result = subprocess.run([sys.executable, '-P', '-m', 'unittest', name], cwd=ROOT, env=env,
                            capture_output=True, text=True)
    return name, result, time.monotonic() - began


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('parts', nargs='*', default=['.'])
    parser.add_argument('-j', '--jobs', type=int, default=min(4, os.cpu_count() or 1))
    args = parser.parse_args()
    names = sorted(set(find(args.parts)))
    if not names:
        parser.error('no tests found')
    failed = []
    with ThreadPoolExecutor(args.jobs) as pool:
        for name, result, seconds in pool.map(run, names):
            lines = result.stderr.strip().splitlines()
            # A file that defines no test would otherwise pass unnoticed.
            ok = not result.returncode and not any(line.startswith('Ran 0 tests') for line in lines)
            count = next((line.split()[1] for line in lines if line.startswith('Ran ')), '?')
            skipped = f', {lines[-1]}' if ok and 'skipped' in lines[-1] else ''
            print(f"{'ok  ' if ok else 'FAIL'} {name}  {count} tests, {seconds:.1f} s{skipped}", flush=True)
            if not ok:
                failed.append(name)
                print(result.stdout + result.stderr, flush=True)
    print(f'{len(names) - len(failed)} of {len(names)} test files passed')
    return bool(failed)


if __name__ == '__main__':
    raise SystemExit(main())
