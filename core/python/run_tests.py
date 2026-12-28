#!/usr/bin/env python3
"""Run the Python tests of the given folders, or all: core/python/run_tests.py hear shape

Each test file runs in its own process, several at a time. A file with many tests is split over
several processes.

They get an empty home and runtime folder, no display and no recorder, and GRUVE_TEST is set. So a
test that forgets a stand-in finds no installed program, settings, running service, microphone or
window. A test file that leaves a program running fails, and the program is ended.
"""
import argparse
import ast
from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import re
import site
import subprocess
import sys
import tempfile
import time

from gruve.core.process import path_in_test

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
        paths = [start] if start.is_file() else start.rglob('test_*.py')
        found = [path for path in paths if not SKIP.intersection(path.relative_to(ROOT).parts)]
        if not found:
            raise SystemExit(f'no tests found in {part}')
        for path in found:
            yield 'gruve.' + '.'.join(path.relative_to(ROOT).with_suffix('').parts), path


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
    with tempfile.TemporaryDirectory(prefix='gruve-') as home:
        return name, *run_in(home, name.split()[0], tests)


def run_in(home, module, tests):
    private = 'XDG_', 'BNUUY_', 'GRUVE_', 'PULSE_', 'PIPEWIRE_'
    screen = 'DISPLAY', 'WAYLAND_DISPLAY', 'XAUTHORITY', 'SWAYSOCK', 'I3SOCK', 'DBUS_SESSION_BUS_ADDRESS'
    env = {key: value for key, value in os.environ.items() if not key.startswith(private) and key not in screen}
    folders = {f'XDG_{name}_HOME': f'{home}/{name.lower()}' for name in ('CONFIG', 'DATA', 'STATE', 'CACHE')}
    env |= {'HOME': home, 'XDG_RUNTIME_DIR': home, 'PYTHONUSERBASE': site.getuserbase(), 'GRUVE_TEST': '1', **folders}
    env['PATH'] = path_in_test(env.get('PATH', os.defpath))
    env['PYTHONPATH'] = os.pathsep.join(filter(None, [str(HERE), env.get('PYTHONPATH')]))
    began = time.monotonic()
    result = subprocess.run([sys.executable, HERE / 'contain.py', sys.executable, '-P', HERE / 'run_group.py', module, *tests],
                            cwd=ROOT, env=env, capture_output=True, text=True)
    return result, time.monotonic() - began


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('parts', nargs='*', default=['.'])
    parser.add_argument('-j', '--jobs', type=int, default=min(4, os.cpu_count() or 1))
    args = parser.parse_args()
    files = sorted(set(find(args.parts)))
    jobs = [job for file in files for job in split(*file)]
    passed, failed = set(), set()
    with ThreadPoolExecutor(args.jobs) as pool:
        for name, result, seconds in pool.map(run, jobs):
            lines = result.stderr.strip().splitlines()
            # A test module can exit successfully during import, before unittest runs.
            count = next((m[1] for line in reversed(lines)
                          if (m := re.fullmatch(r'Ran (\d+) tests? in .+s', line))), '?')
            module = name.split()[0]
            if result.returncode or count in ('?', '0'):
                failed.add(module)
                print(f'FAIL {name}  {count} tests, {seconds:.1f} s', flush=True)
                print(result.stdout + result.stderr, flush=True)
                continue
            reason = next((s for s in lines if s.startswith(f'Skipped {module}: ')), None)
            if reason:
                print(f'skip {name}  {reason.partition(": ")[2]}, {seconds:.1f} s', flush=True)
            else:
                passed.add(module)
                skipped = f', {lines[-1]}' if 'skipped' in lines[-1] else ''
                print(f'ok   {name}  {count} tests, {seconds:.1f} s{skipped}', flush=True)
    skipped_files = len(files) - len(passed | failed)
    extra = f', {skipped_files} skipped' if skipped_files else ''
    print(f'{len(passed - failed)} of {len(files)} test files passed{extra}')
    return bool(failed)


if __name__ == '__main__':
    raise SystemExit(main())
