"""Cancellation-isolated refresh ownership for this application's credential store.

The short-lived helper starts a new session, so caller timeout/killpg cannot
interrupt rotating refresh -> durable save. This is NOT crash-proof OAuth:
whole-service cgroup kills and host shutdown still kill it. Callers time out
without killing the helper. Lock acquisition and normal HTTP operations are
bounded; malicious network trickling or stalled disk persistence can extend
helper lifetime. Never impose an asynchronous deadline on rotate -> save.
"""
from __future__ import annotations

import argparse
import fcntl
import os
from pathlib import Path
import subprocess
import sys
import threading
import time
import uuid

from . import auth_path, load, locked_store, save

CALLER_WAIT = 45.0


def _environment() -> dict:
    """The caller may have found this package without PYTHONPATH; the worker needs it there."""
    package = str(Path(__file__).resolve().parents[1] / "python")
    others = [path for path in os.environ.get("PYTHONPATH", "").split(os.pathsep) if path and path != package]
    return os.environ | {"PYTHONPATH": os.pathsep.join([*others, package])}


def _remaining(deadline: float) -> float:
    remaining = deadline - time.monotonic()
    if remaining <= 0:
        raise RuntimeError("Voice credential refresh is still running; its worker was not cancelled")
    return remaining


def _guard(fd: int, deadline: float) -> bool:
    waited = False
    while True:
        _remaining(deadline)
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            return waited
        except BlockingIOError:
            waited = True
            time.sleep(min(0.05, _remaining(deadline)))


def _outcome_error(outcome: dict) -> None:
    from .xai import OAuthError
    if outcome.get("kind") == "oauth":
        raise OAuthError(int(outcome["status"]), str(outcome["code"]))
    raise RuntimeError("Independent voice credential refresh failed; retry or enroll again if required")


def token_from_store() -> str:
    from .xai import _cached_token
    started = time.monotonic()
    deadline = started + CALLER_WAIT
    with locked_store(timeout=_remaining(deadline)) as path:
        token = _cached_token(load(path))
        if token is not None:
            return token
    boot = Path("/proc/sys/kernel/random/boot_id").read_text().strip()
    result_path = path.parent / "refresh-result.json"
    fd = os.open(path.parent / "refresh-worker.lock", os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW, 0o600)
    generation = None
    try:
        os.fchmod(fd, 0o600)
        waited = _guard(fd, deadline)
        while True:
            # Always prefer a freshly persisted token over any prior result file.
            with locked_store(timeout=_remaining(deadline)) as current:
                token = _cached_token(load(current))
                if token is not None:
                    return token
            if result_path.exists():
                outcome = load(result_path)
                matching = outcome.get("generation") == generation if generation else outcome.get("boot") == boot and outcome.get("completed_at", 0) >= started
                if matching and outcome.get("state") == "error":
                    _outcome_error(outcome)
            if waited or generation is not None:
                raise RuntimeError("Voice refresh worker ended without a fresh token; no automatic retry was started")
            generation = uuid.uuid4().hex
            save(result_path, {"state": "running", "generation": generation, "boot": boot})
            process = subprocess.Popen(
                [sys.executable, "-P", "-m", "gruve.core.signin.refresh_worker", "--guard-fd", str(fd), "--generation", generation],
                stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                start_new_session=True, pass_fds=(fd,), env=_environment(),
            )
            # close(), NEVER LOCK_UN: the child inherited this same flock owner.
            os.close(fd)
            fd = -1
            threading.Thread(target=process.wait, daemon=True).start()
            fd = os.open(path.parent / "refresh-worker.lock", os.O_RDWR | os.O_NOFOLLOW)
            waited = _guard(fd, deadline)
    finally:
        if fd >= 0:
            os.close(fd)


def run_worker(guard_fd: int, generation: str) -> int:
    from .xai import OAuthError, _refresh_in_worker
    outcome = {"generation": generation, "boot": Path("/proc/sys/kernel/random/boot_id").read_text().strip()}
    try:
        # The inherited descriptor must remain open through the durable result.
        fcntl.flock(guard_fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        try:
            _refresh_in_worker()
            outcome["state"] = "ok"
        except OAuthError as error:
            outcome.update(state="error", kind="oauth", status=error.status, code=error.code)
        except Exception:
            # Never reflect arbitrary network/parser exceptions or response bodies.
            outcome.update(state="error", kind="refresh_failed")
        outcome["completed_at"] = time.monotonic()
        save(auth_path().parent / "refresh-result.json", outcome)
        return 0 if outcome["state"] == "ok" else 1
    finally:
        os.close(guard_fd)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--guard-fd", required=True, type=int)
    parser.add_argument("--generation", required=True)
    args = parser.parse_args()
    try:
        return run_worker(args.guard_fd, args.generation)
    except Exception:
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
