"""The desktop control surface used by the NeoPi voice tools and the Qt menu.

Inputs are data. No shell interpolation, simulated UI input or config includes.
Return only the named setting, never a whole controller snapshot or key file.
"""

from dataclasses import asdict, replace
from http.client import HTTPConnection
import json
import os
from pathlib import Path
import re
import socket
import subprocess
import sys
import time

from ..core.control import peer, request
from ..core.engines import AFTER_STOP, RECOGNITION, SEGMENTED, STREAMING
from ..core.gates import CaptureOptions
from ..core.process import detach, refuse_in_test
from ..core.segmentation import Segmentation
from ..core.menu_window import current
from . import choices, selection
from .history import History

PAGES = (
    "home",
    "voice",
    "debug",
    "recognition",
    "post_processors",
    "studio",
    "history",
    "privacy",
    "overlay",
    "delivery",
    "voices",
    "phone",
    "keys",
    "more",
)
MARKERS = {"show_words": "show-words", "hide_last_preview": "hide-last-preview"}
CAPTURE = ("detector", "threshold", "floor_db", "band_percent", "max_seconds", "timeout")
CUTS = ("soft", "hard", "pause_db")
CANVAS_PORT = 8790


def call_socket():
    # An operator with an isolated runtime can supply its own profile socket.
    override = os.environ.get("GRUVE_LIVE_SOCKET")
    return (
        Path(override)
        if override
        else Path(os.environ["XDG_RUNTIME_DIR"]) / "gruve/profiles/codex/converse.sock"
    )


def voice(payload, *, timeout=3):
    with socket.socket(socket.AF_UNIX) as sock:
        sock.settimeout(timeout)
        sock.connect(str(call_socket()))
        if peer(sock)[1] != os.getuid():
            raise RuntimeError("The voice service belongs to another user.")
        sock.sendall(json.dumps(payload).encode() + b"\n")
        with sock.makefile("rb") as reader:
            raw = reader.readline(26 * 1024 * 1024)
    if not raw.endswith(b"\n"):
        raise RuntimeError("No complete voice receipt. Check the current state before retrying.")
    response = json.loads(raw)
    if "error" in response:
        raise ValueError(response["error"])
    return response


def live(action, **data):
    return voice({"live_control": {"action": action, **data}})["result"]


def monitors():
    """The same logical RandR names used by the floating overlay."""
    refuse_in_test("xrandr")
    result = subprocess.run(
        ["xrandr", "--listactivemonitors"], text=True, capture_output=True, timeout=3, check=True
    )
    screens = []
    for line in result.stdout.splitlines():
        item = re.match(r"^\s*\d+:\s+([+*]*)(\S+)\s+(\d+)/\d+x(\d+)/\d+([+-]\d+)([+-]\d+)", line)
        if item:
            flags, name, w, h, x, y = item.groups()
            screens.append(
                dict(name=name, primary="*" in flags, width=int(w), height=int(h), x=int(x), y=int(y))
            )
    if not screens:
        raise RuntimeError("No active X11 outputs.")
    if not any(s["primary"] for s in screens):
        at_zero = next(
            (s for s in screens if s["x"] <= 0 < s["x"] + s["width"] and s["y"] <= 0 < s["y"] + s["height"]),
            screens[0],
        )
        at_zero["primary"] = True
    return screens


def display_name(value, screens):
    if not isinstance(value, str):
        raise ValueError("Choose primary, secondary or a connected monitor by name.")
    value = value.strip().lower()
    if value == "primary":
        return "primary"
    for s in screens:
        if s["name"].lower() == value or (value == "secondary" and not s["primary"]):
            return s["name"]
    raise ValueError("Monitor unavailable. Choose from " + ", ".join(s["name"] for s in screens))


def boolean(v):
    if type(v) is not bool:
        raise ValueError("Choose true or false.")
    return v


def mark(root, name, enabled):
    path = root / name
    if path.is_symlink() or (path.exists() and not path.is_file()):
        raise ValueError("Unexpected settings marker.")
    if enabled:
        if not path.exists():
            path.touch(mode=0o600, exist_ok=False)
    else:
        path.unlink(missing_ok=True)


def audio(name, root):
    route = RECOGNITION.get(name)
    if not route or route.mode not in (AFTER_STOP, STREAMING, SEGMENTED):
        return None
    if route.mode == SEGMENTED:
        cut = Segmentation.read(route.provider, root)
        return replace(cut, capture=cut.options)
    return CaptureOptions.read(route.provider, route.mode, root)


def configure(home, runtime, engine, key, value):
    file = selection.settings_path(engine, home.root)
    revision = selection.revision(file)
    before = audio(engine, home.root)
    if key in CUTS and isinstance(before, Segmentation):
        after = replace(before, **{key: value})
    elif key in CAPTURE:
        is_segmented = isinstance(before, Segmentation)
        options = before.options if is_segmented else before
        result = replace(options, **{key: value})
        after = replace(before, capture=result, speech_only=result.enabled) if is_segmented else result
    else:
        raise ValueError("That setting is unavailable for the selected mode.")
    change = dict(
        command="configure",
        name=engine,
        root=str(home.root.resolve()),
        revision=revision,
        settings=asdict(after),
    )
    selection.configure(engine, home.root, change)
    response = request(runtime, change, reply=15)
    if response["engine"] != engine or audio(engine, home.root) != after:
        raise RuntimeError("The audio settings changed before confirmation. Refresh settings.")


def change(home, runtime, history, data):
    key, value = data.get("key"), data["value"]
    if key in MARKERS:
        mark(home.root, MARKERS[key], boolean(value))
    elif key == "history":
        history.configure(home, runtime, boolean(value))
    elif key == "retry_paused":
        from ..transcribe.retries import retry_paused_file

        path = retry_paused_file()
        path.parent.mkdir(parents=True, mode=0o700, exist_ok=True)
        mark(path.parent, path.name, boolean(value))
    elif key in ("post_processor", "delivery"):
        if not isinstance(value, str):
            raise ValueError("Choose a saved name or none.")
        name = home.preset() if key == "delivery" else None if value == "none" else value
        if name is not None and name not in home.processor_names():
            raise ValueError("Choose a saved post-processor from settings.")
        choice = choices.review(home, name, value if key == "delivery" else None)
        if key == "delivery" and choice["action"]:
            raise ValueError("The selected post-processor owns delivery.")
        active = None
        if boolean(data.get("current", False)):
            active = request(runtime, {"command": "status"}, reply=3).get("recording_plan")
        cmd = choices.command(
            home,
            choice,
            current=active,
            keep_delivery=key == "post_processor",
            allow_luna=boolean(data.get("allow_luna", False)),
            allow_action=boolean(data.get("allow_action", False)),
        )
        result = request(runtime, cmd, reply=12)
        return {k: result.get(k) for k in ("applied", "reason")}
    elif key == "engine":
        if (
            not isinstance(value, str)
            or value not in request(runtime, {"command": "engines"}, reply=4)["engines"]
        ):
            raise ValueError("Choose an available engine name from settings.")
        result = request(runtime, {"command": "engine", "name": value}, reply=15)
        if result.get("engine") != value:
            raise RuntimeError("Engine change unconfirmed. Refresh settings.")
    elif key in CAPTURE or key in CUTS:
        configure(home, runtime, request(runtime, {"command": "status"}, reply=4)["engine"], key, value)
    else:
        raise ValueError("Unknown setting. Inspect settings for available names.")
    return {}


def canvas_running(port):
    """Re-use only a known Canvas page. Do not open an unrelated service on its port."""
    client = HTTPConnection("127.0.0.1", port, timeout=1)
    try:
        client.request("GET", "/")
        res = client.getresponse()
        start = res.read(8192).lower()
        if res.status != 200 or not re.search(rb"<title>(?:gruve|voice) canvas[^<]*</title>", start):
            raise RuntimeError("A different service is using the Voice Canvas port.")
        return True
    except ConnectionRefusedError:
        return False
    finally:
        client.close()


def canvas(port=CANVAS_PORT):
    tool = Path.home() / ".local/bin/gruve-canvas"
    existing = canvas_running(port)
    if not existing:
        if not os.access(tool, os.X_OK):
            raise RuntimeError("Voice Canvas is not installed.")
        detach([str(tool), "--port", str(port)])
        until = time.monotonic() + 10
        while not canvas_running(port):
            if time.monotonic() >= until:
                raise RuntimeError("Voice Canvas did not confirm startup.")
            time.sleep(0.1)
    url = f"http://127.0.0.1:{port}/"
    detach(["xdg-open", url])
    return {"canvas": "already running" if existing else "started", "url": url, "viewer": "requested"}


def menu(runtime, page):
    if page not in PAGES:
        raise ValueError("Unknown menu page.")
    tool = Path.home() / ".local/bin/gruve"
    if not os.access(tool, os.X_OK):
        raise RuntimeError("The native GRUVE menu is unavailable.")
    entry = current(runtime)
    if not entry:
        detach([str(tool), "menu", "--page", page])
        until = time.monotonic() + 8
        while not current(runtime):
            if time.monotonic() >= until:
                raise RuntimeError("No menu window registered. Check the desktop session.")
            time.sleep(0.07)
        return {"menu": "opened", "page": page}
    return open_page(runtime, entry, page)


def open_page(runtime, entry, page):
    """An existing menu may own an unsaved draft. Navigate in the same process."""
    with socket.socket(socket.AF_UNIX) as s:
        s.settimeout(4)
        s.connect(str(runtime / f"menu-{entry[0]}.sock"))
        if peer(s) != (int(entry[0]), os.getuid()):
            raise RuntimeError("Menu changed while opening.")
        s.sendall(json.dumps({"page": page}).encode() + b"\n")
        with s.makefile("rb") as f:
            answer = json.loads(f.readline(4096))
        if answer.get("error"):
            raise RuntimeError(answer["error"])
        return answer


def save_payload(record, folder):
    """Save the exact UTF-8 contents. The filename labels the data without modifying its bytes."""
    import hashlib
    import tempfile

    if not record.get("payload"):
        raise ValueError("No captured handoff. Enable debug before speaking.")
    raw = record["payload"].encode("utf-8")
    if len(raw) != record["bytes"] or hashlib.sha256(raw).hexdigest() != record["sha256"]:
        raise RuntimeError("The handoff does not match its receipt.")
    folder.mkdir(mode=0o700, parents=True, exist_ok=True)
    if folder.is_symlink() or folder.stat().st_uid != os.getuid():
        raise RuntimeError("Unexpected export folder.")
    with tempfile.NamedTemporaryFile(
        prefix=f"epsilon-handoff-{record['id']}-", suffix=".debug.txt", dir=folder, delete=False
    ) as stream:
        stream.write(raw)
        return {
            "path": stream.name,
            "bytes": len(raw),
            "sha256": record["sha256"],
            "matches_provider_input": record["matches_provider_input"],
            "kind": record["kind"],
        }


def dispatch(data, home, runtime, state):
    if not isinstance(data, dict) or not isinstance(data.get("action"), str):
        raise ValueError("Supply a control action.")
    # Providers with strict function arguments can send null for unused options.
    data = {k: v for k, v in data.items() if k == "value" or v is not None}
    action = data["action"]
    if action == "menu":
        return menu(runtime, data.get("page") or "home")
    if action == "canvas":
        return canvas()
    if action == "monitors":
        return {"monitors": monitors()}
    if action == "move_overlay":
        return live("display", monitor=display_name(data.get("monitor"), monitors()))
    if action == "preview":
        return live("display", preview=boolean(data.get("enabled")))
    if action in ("debug_read", "debug_export"):
        record = live("debug_read", id=data.get("id"))
        if action == "debug_export":
            return save_payload(record, state.parent / "live-debug")
        return record
    if action in ("debug_start", "debug_stop", "debug_clear"):
        return live(action)
    if action not in ("set", "settings", "status"):
        raise ValueError("Unknown GRUVE action.")
    history = History(state)
    if action == "set" and ("value" not in data or not isinstance(data.get("key"), str)):
        raise ValueError("Supply one setting key and value.")
    receipt = change(home, runtime, history, data) if action == "set" else {}
    from ..transcribe.retries import retry_paused_file

    result = dict(
        **receipt,
        post_processor=home.preset() or "none",
        delivery=home.input_method(),
        history=history.enabled(),
        retry_paused=retry_paused_file().exists(),
        **{k: (home.root / marker).exists() for k, marker in MARKERS.items()},
    )
    try:
        active = request(runtime, {"command": "status"}, reply=4)
        result.update({k: active.get(k) for k in ("engine", "state", "pipeline")})
        if plan := active.get("recording_plan"):
            result["processing_now"] = plan.get("preset") or "none"
    except (OSError, RuntimeError):
        result["state"] = "offline"
    try:
        result["live"] = voice({"status": True})["status"].get("live")
    except (OSError, ValueError, RuntimeError):
        result["live"] = None
    if action == "settings":
        result.update(
            post_processors=home.processor_names(), deliveries=home.input_names(), pages=list(PAGES)
        )
        if "engine" in result:
            result["engines"] = request(runtime, {"command": "engines"}, reply=4)["engines"]
    if result.get("engine"):
        try:
            prefs = audio(result["engine"], home.root)
            if prefs:
                result["capture"] = asdict(prefs.options if isinstance(prefs, Segmentation) else prefs)
            if isinstance(prefs, Segmentation):
                result["segments"] = {k: getattr(prefs, k) for k in CUTS}
        except (OSError, ValueError):
            result["capture_error"] = "See recognition settings."
    return result


def run(args, home):
    data = json.load(sys.stdin)
    result = dispatch(data, home, args.runtime, args.state)
    print(json.dumps(result, ensure_ascii=False))
    return 0
