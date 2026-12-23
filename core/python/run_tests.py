#!/usr/bin/env python3
"""Run the Python tests of the given folders, or all: core/python/run_tests.py hear shape

Each test file runs in its own process, several at a time. A file with many tests is split over
several processes.
"""
import argparse
import ast
from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import subprocess
import sys
import time

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
# Built or foreign code, and the old whiteboard, which has its own test command.
SKIP = {'archive', 'node_modules', 'target', 'vendor'}
MANY = 20
# A class with another base may inherit tests, which are not in its text.
PLAIN = {'TestCase', 'IsolatedAsyncioTestCase', 'unittest.TestCase', 'unittest.IsolatedAsyncioTestCase'}


def find(parts):
    for part in parts:
        start = (ROOT / part).resolve()
        for path in [start] if start.is_file() else start.rglob('test_*.py'):
            relative = path.relative_to(ROOT)
            if not SKIP.intersection(relative.parts):
                yield 'gruve.' + '.'.join(relative.with_suffix('').parts), path


def split(name, path):
    """The file as a whole, or its tests in groups of at most MANY."""
    try:
        groups = [group for group in ast.parse(path.read_text()).body if isinstance(group, ast.ClassDef)]
    except SyntaxError:  # Running it reports that.
        return [(name, [name])]
    if any(ast.unparse(base) not in PLAIN for group in groups for base in group.bases):
        return [(name, [name])]
    tests = [f'{name}.{group.name}.{test.name}' for group in groups for test in group.body
             if isinstance(test, (ast.FunctionDef, ast.AsyncFunctionDef)) and test.name.startswith('test')]
    parts = -(-len(tests) // MANY)
    if parts < 2:
        return [(name, [name])]
    # Every so-many-th test, because slow ones tend to stand together.
    return [(f'{name} {i + 1}/{parts}', tests[i::parts]) for i in range(parts)]


def run(job):
    name, tests = job
    env = dict(os.environ)
    env['PYTHONPATH'] = os.pathsep.join(filter(None, [str(HERE), env.get('PYTHONPATH')]))
    began = time.monotonic()
    result = subprocess.run([sys.executable, '-P', '-m', 'unittest', *tests], cwd=ROOT, env=env,
                            capture_output=True, text=True)
    return name, result, time.monotonic() - began


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('parts', nargs='*', default=['.'])
    parser.add_argument('-j', '--jobs', type=int, default=min(4, os.cpu_count() or 1))
    args = parser.parse_args()
    files = sorted(set(find(args.parts)))
    if not files:
        parser.error('no tests found')
    jobs = [job for file in files for job in split(*file)]
    failed = set()
    with ThreadPoolExecutor(args.jobs) as pool:
        for name, result, seconds in pool.map(run, jobs):
            lines = result.stderr.strip().splitlines()
            # A file that defines no test would otherwise pass unnoticed.
            ok = not result.returncode and not any(line.startswith('Ran 0 tests') for line in lines)
            count = next((line.split()[1] for line in lines if line.startswith('Ran ')), '?')
            skipped = f', {lines[-1]}' if ok and 'skipped' in lines[-1] else ''
            print(f"{'ok  ' if ok else 'FAIL'} {name}  {count} tests, {seconds:.1f} s{skipped}", flush=True)
            if not ok:
                failed.add(name.split()[0])
                print(result.stdout + result.stderr, flush=True)
    print(f'{len(files) - len(failed)} of {len(files)} test files passed')
    return bool(failed)


if __name__ == '__main__':
    raise SystemExit(main())
