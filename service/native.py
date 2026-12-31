"""The desktop control surface used by the NeoPi voice tools and the Qt menu.

Inputs are data. No shell interpolation, simulated UI input or config includes.
Return only the named setting, never a whole controller snapshot or key file.
"""

from http.client import HTTPConnection
import json
import os
from pathlib import Path
import re
import socket
import subprocess
import sys
import time

from ..core.control import peer
from ..core.process import detach, refuse_in_test
from ..core.menu_window import current
from . import authoring, profiles, settings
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


def wanted_changes(data):
    """The settings to change: several in `changes`, or the older single key and value."""
    if "changes" not in data:
        if "value" not in data or not isinstance(data.get("key"), str):
            raise ValueError("Supply changes, or one setting key and value.")
        return {data["key"]: data["value"]}
    if "key" in data or data.get("value") is not None:
        raise ValueError("Supply either changes or one key and value.")
    return data["changes"]


def change(desk, data):
    report = settings.change(desk, wanted_changes(data))
    if report.error and "changes" not in data:
        raise report.error
    result = dict(report.receipt, changed=report.changed)
    if report.error:
        error = str(report.error) or type(report.error).__name__
        result.update(failed=dict(settings=report.failed, error=error), not_changed=report.not_changed)
    return result


def status(desk):
    """What is active now, in one reply. Never the words of a recording."""
    result, missing = settings.values(desk, [name for name in settings.SETTINGS if name != "api_keys"])
    # The groups are the older form of these settings, which the voice tools already read.
    for group, names in (("capture", settings.CAPTURE), ("segments", settings.CUTS)):
        if values := {name: result.pop(name) for name in names if name in result}:
            result[group] = values
    # A setting that the current choice does not have is no fault. The inventory explains it.
    unavailable = {name: why for name, why in missing.items() if name not in (*settings.CUTS, *settings.CAPTURE)}
    if "capture" not in result:
        try:
            desk.audio()
        except Exception as error:
            unavailable["capture"] = str(error)
    try:
        name = desk.home.preset()
        result["post_processor_kind"] = profiles.kind(desk.home, name) if name else "none"
    except (OSError, ValueError) as error:
        unavailable["post_processor_kind"] = str(error)
    if unavailable:
        result["unavailable"] = unavailable
    try:
        active = desk.recording()
        result.update({k: active.get(k) for k in ("state", "pipeline")})
        if plan := active.get("recording_plan"):
            result["processing_now"] = plan.get("preset") or "none"
    except (OSError, RuntimeError):
        result["state"] = "offline"
    try:
        result["live"] = voice({"status": True})["status"].get("live")
    except (OSError, ValueError, RuntimeError):
        result["live"] = None
    return result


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


def menu(runtime, page, profile=None):
    """Open a page. On the Studio page a post-processor can be shown."""
    if page not in PAGES:
        raise ValueError("Unknown menu page.")
    tool = Path.home() / ".local/bin/gruve"
    if not os.access(tool, os.X_OK):
        raise RuntimeError("The native GRUVE menu is unavailable.")
    entry = current(runtime)
    if not entry:
        detach([str(tool), "menu", "--page", page, *([f"--profile={profile}"] if profile else [])])
        until = time.monotonic() + 8
        while not current(runtime):
            if time.monotonic() >= until:
                raise RuntimeError("No menu window registered. Check the desktop session.")
            time.sleep(0.07)
        return {"menu": "opened", "page": page, **({"profile": profile} if profile else {})}
    return open_page(runtime, entry, page, profile)


def open_page(runtime, entry, page, profile=None):
    """An existing menu may own an unsaved draft. Navigate in the same process."""
    with socket.socket(socket.AF_UNIX) as s:
        s.settimeout(4)
        s.connect(str(runtime / f"menu-{entry[0]}.sock"))
        if peer(s) != (int(entry[0]), os.getuid()):
            raise RuntimeError("Menu changed while opening.")
        s.sendall(json.dumps({"page": page, "profile": profile}).encode() + b"\n")
        with s.makefile("rb") as f:
            try:
                answer = json.loads(f.readline(4096))
            except TimeoutError:
                raise RuntimeError("The GRUVE window did not finish opening this page. Look at it first.") from None
        if answer.get("error"):
            raise RuntimeError(answer["error"])
        if profile and answer.get("profile") != profile:  # A window from before this was possible.
            raise RuntimeError(f"Studio is open but did not show {profile}. Close the GRUVE window and try again.")
        return answer


def make_way(runtime, entry, release):
    """Ask a window from another release to close. True once it has agreed to.

    It closes the way its close button does, so unsaved edits still raise its own question.
    """
    try:
        with socket.socket(socket.AF_UNIX) as s:
            s.settimeout(4)
            s.connect(str(runtime / f"menu-{entry[0]}.sock"))
            if peer(s) != (int(entry[0]), os.getuid()):
                return False
            s.sendall(json.dumps({"replace": release}).encode() + b"\n")
            with s.makefile("rb") as f:
                return json.loads(f.readline(4096)).get("menu") == "closing"
    except (OSError, ValueError, AttributeError):
        return False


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


def profile(data, home, runtime, state):
    """Everything about post-processors except making one active, which is a setting."""
    action, name = data["action"], data.get("name")
    if action == "profile_list":
        return profiles.listing(home)
    if action == "profile_show":
        return profiles.show(home, name)
    if action == "profile_create":
        return profiles.create(home, name, race=data.get("race", False))
    if action == "profile_duplicate":
        return profiles.duplicate(home, name, data.get("new_name"))
    if action == "profile_live_editing":
        options = {key: data[key] for key in ("repairs", "context", "allow_luna") if key in data}
        return profiles.live_editing(home, name, data.get("mode"), **options)
    drafts = state.parent / "post-processor-drafts"
    if action == "profile_draft":
        options = {key: data[key] for key in ("new_name", "based_on", "writer") if key in data}
        return authoring.draft(home, drafts, data.get("request"), name=name, **options)
    if action == "profile_save":
        return authoring.save(home, drafts, data.get("draft"))
    if action == "profile_open":
        return menu(runtime, "studio", profiles.find(home, name))
    raise ValueError("Unknown post-processor action.")


def conversations(data):
    """List, open, begin or rename a voice conversation for an assistant."""
    action = data["action"].removeprefix("conversation_")
    if action == "list":
        rows = voice({"conversations": True})["conversations"]
        # An assistant needs the IDs to read out, not the paths or the terminal commands.
        return {"conversations": [
            {key: row.get(key) for key in ("id", "title", "open", "began", "last_used")}
            | {who: (row.get(who) or {}).get("id") for who in ("number_one", "epsilon")}
            for row in rows]}
    if action in ("open", "rename") and not data.get("which"):
        raise ValueError("Say which conversation: its number, or words from its title.")
    if action == "open":
        request = dict(action="open", which=str(data["which"]))
    elif action == "rename":
        request = dict(action="rename", which=str(data["which"]), title=str(data.get("title") or ""))
    elif action in ("new", "stay"):
        request = dict(action=action)
    else:
        raise ValueError("Unknown conversation action.")
    if action in ("open", "new"):
        # The assistant that asks is inside the conversation that is left. Its turn ends first.
        request["after_turn"] = True
    return voice({"conversation": request})["result"]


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
    if action == "speech":  # What the frontend says. Her microphone has its own control.
        return live("speech", muted=settings.boolean(data.get("muted")))
    if action == "preview":
        return live("display", preview=settings.boolean(data.get("enabled")))
    if action in ("debug_read", "debug_export"):
        record = live("debug_read", id=data.get("id"))
        if action == "debug_export":
            return save_payload(record, state.parent / "live-debug")
        return record
    if action in ("debug_start", "debug_stop", "debug_clear"):
        return live(action)
    if action.startswith("conversation_"):
        return conversations(data)
    if action == "profile_use":
        if not data.get("name"):
            raise ValueError("Say which post-processor to use, or none.")
        name = data["name"] if data["name"] == "none" else profiles.find(home, data["name"])
        data = {k: v for k, v in data.items() if k != "changes"} | dict(key="post_processor", value=name)
        action = "set"
    elif action.startswith("profile_"):
        return profile(data, home, runtime, state)
    if action not in ("set", "settings", "status"):
        raise ValueError("Unknown GRUVE action.")
    history = History(state)
    options = {k: data[k] for k in ("current", "allow_luna", "allow_action") if k in data}
    if action == "settings":
        return dict(settings=settings.inventory(settings.Desk(home, runtime, history)), pages=list(PAGES))
    receipt = change(settings.Desk(home, runtime, history, options), data) if action == "set" else {}
    # Look again after a change, so that the reply says what is true now.
    return dict(status(settings.Desk(home, runtime, history)), **receipt)


def run(args, home):
    data = json.load(sys.stdin)
    result = dispatch(data, home, args.runtime, args.state)
    print(json.dumps(result, ensure_ascii=False))
    return 0
