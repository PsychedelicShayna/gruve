"""Every setting of the menu in one catalogue: what it is now, what it may be, and how to change it.

A setting is added once, to SETTINGS. The inventory, the current state and changes all come from
there. Writers use the validation and the services that the menu uses. Nothing here needs Qt.
"""

from dataclasses import asdict, dataclass, replace
import re
import subprocess
from typing import Any, Callable

from ..core import control
from ..core.engines import AFTER_STOP, PROVIDERS, RECOGNITION, SEGMENTED, STREAMING, Recognition
from ..core.gates import CaptureOptions
from ..core.paths import SPEECH, runtime_folder, settings_folder
from ..core.process import refuse_in_test, testing
from ..core.segmentation import Segmentation
from ..core.signin import keys
from ..shape.filters.stages import Luna
from ..speak.dispatch.voice_card import PARAMETERS, validate_parameter
from . import choices, selection

ROUTE = ("provider", "mode", "model", "engine")
CAPTURE = ("detector", "threshold", "floor_db", "band_percent", "max_seconds", "timeout")
CUTS = ("soft", "hard", "pause_db")
SOUNDS = "gruve-sound-follow.service"
ON_OFF = [True, False]


class Desk:
    """One look at this profile and its services. Ask each service at most once, also when it fails."""

    def __init__(self, home, runtime, history, options=None):
        self.home, self.runtime, self.history = home, runtime, history
        self.options = options or {}
        self._answers = {}

    def once(self, name, ask):
        if name not in self._answers:
            try:
                self._answers[name] = ask(), None
            except Exception as error:
                self._answers[name] = None, error
        value, error = self._answers[name]
        if error:
            raise error
        return value

    def recorder(self, message, reply):
        return ask(self.runtime, message, "GRUVE recorder", reply=reply)

    def recording(self):
        return self.once("recording", lambda: self.recorder({"command": "status"}, 4))

    def catalog(self):
        return self.once("catalog", lambda: self.recorder({"command": "engines"}, 4))

    def route(self):
        return route(self.recording()["engine"])

    def audio(self):
        return self.once("audio", lambda: audio(self.recording()["engine"], self.home.root))

    def speech(self):
        return self.once("speech", lambda: speech({"command": "status"}, reply=4))

    def voices(self):
        return self.once("voices", lambda: {v["id"]: v for v in roster(self.speech()["choice"])})


def ask(runtime, message, service, *, connect=3, reply=None):
    try:
        return control.request(runtime, message, connect=connect, reply=reply)
    except (FileNotFoundError, ConnectionRefusedError):
        raise ConnectionRefusedError(f"The {service} is not running.") from None
    except TimeoutError:
        raise TimeoutError(f"The {service} did not answer in time. A change may still have reached it.") from None
    except (ConnectionError, ValueError):
        raise ConnectionError(f"The {service} gave no complete answer. A change may have reached it.") from None


# Choosing by name. A model may say "after stop", "After Stop" or "after_stop".


def plain(text):
    return re.sub(r"[\s._·-]+", "", text.casefold())


def pick(what, value, options):
    """The one option that has this id or one of these other names."""
    if isinstance(value, str):
        if value in options:
            return value
        found = [key for key, names in options.items() if plain(value) in map(plain, (key, *names))]
        if value and len(found) == 1:
            return found[0]
    listed = ", ".join(f"{key} ({names[0]})" if names and plain(names[0]) != plain(key) else key
                       for key, names in options.items())
    raise ValueError(f"Unknown {what}: {value!r}. Choose from {listed}.")


def boolean(value):
    if type(value) is not bool:
        raise ValueError("Choose true or false.")
    return value


# Speech recognition: provider, mode and model together name one engine.


def route(engine):
    return RECOGNITION.get(engine) or Recognition("custom", engine, "Custom", engine)


def provider_name(provider):
    return PROVIDERS.get(provider, "Custom engines")


def model_name(item):
    return item.label.removesuffix(f" · {item.mode}")


def distinct(values):
    return list(dict.fromkeys(values))


def providers(names):
    """What can be chosen, as provider, mode and model."""
    result = {}
    for item in map(route, names):
        entry = result.setdefault(item.provider, dict(name=provider_name(item.provider), modes={}))
        retires = f", retires {item.retires}" if item.legacy else ""
        entry["modes"].setdefault(item.mode, {})[item.model] = model_name(item) + retires
    return result


def resolve_engine(wanted, names, current):
    """The engine for a choice of provider, mode or model. What is not named stays, if it can."""
    if "engine" in wanted:
        if len(wanted) > 1:
            raise ValueError("Choose an engine, or a provider, mode and model. Not both.")
        if wanted["engine"] not in names:
            raise ValueError("Choose an available engine name from settings.")
        return wanted["engine"]
    routes = {name: route(name) for name in names}
    now = route(current)
    labels = {p: (provider_name(p),) for p in distinct(r.provider for r in routes.values())}
    provider = pick("provider", wanted["provider"], labels) if "provider" in wanted else now.provider

    def is_model(item):
        value = wanted["model"]
        return isinstance(value, str) and plain(value) in (plain(item.model), plain(model_name(item)))

    if "model" in wanted and "provider" not in wanted:
        owners = distinct(r.provider for r in routes.values() if is_model(r))
        if provider not in owners and len(owners) == 1:
            provider = owners[0]
    own = {name: item for name, item in routes.items() if item.provider == provider}
    modes = distinct(item.mode for item in own.values())
    if "mode" in wanted:
        every = distinct(item.mode for item in routes.values())
        mode = pick("mode", wanted["mode"], dict.fromkeys(every, ()))
        if mode not in modes:
            others = distinct(item.provider for item in routes.values() if item.mode == mode)
            raise ValueError(f"{provider_name(provider)} has no {mode} mode, only {', '.join(modes) or 'none'}. "
                             f"{mode} works with {', '.join(others)}.")
        own = {name: item for name, item in own.items() if item.mode == mode}
    if "model" in wanted:
        own = {name: item for name, item in own.items() if is_model(item)}
        if not own:
            offered = distinct(r.model for r in routes.values() if r.provider == provider
                               and ("mode" not in wanted or r.mode == mode))
            place = f" in {mode} mode" if "mode" in wanted else ""
            raise ValueError(f"{provider_name(provider)} has no model {wanted['model']!r}{place}. "
                             f"Choose from {', '.join(offered)}.")
    if not own:
        raise ValueError(f"{provider_name(provider)} is not available.")
    # As in the menu: keep the mode and then the model. Otherwise take the first current model.
    kept = [name for name, item in own.items() if item.mode == now.mode]
    if not kept:
        first = next(iter(own.values())).mode
        kept = [name for name, item in own.items() if item.mode == first]
    return next((name for name in kept if own[name].model == now.model),
                next((name for name in kept if not own[name].legacy), kept[0]))


def audio(engine, root):
    """The capture settings of an engine, or None if it manages its own."""
    item = route(engine)
    if item.mode == SEGMENTED:
        cut = Segmentation.read(item.provider, root)
        return replace(cut, capture=cut.options)
    if item.mode in (AFTER_STOP, STREAMING):
        return CaptureOptions.read(item.provider, item.mode, root)
    return None


def capture_of(settings):
    return settings.options if isinstance(settings, Segmentation) else settings


def edit_audio(before, wanted, mode):
    cuts = {key: value for key, value in wanted.items() if key in CUTS}
    gates = {key: value for key, value in wanted.items() if key in CAPTURE}
    if cuts and not isinstance(before, Segmentation):
        raise ValueError(f"{', '.join(cuts)} can only be set in {SEGMENTED} mode. This is {mode}.")
    options = replace(capture_of(before), **gates)
    if not isinstance(before, Segmentation):
        return options
    return replace(before, capture=options, speech_only=options.enabled, **cuts)


def plan_recognition(desk, wanted):
    """The engine and its audio settings are one request. The recorder accepts or refuses both."""
    catalog, root = desk.catalog(), desk.home.root
    chosen = {key: value for key, value in wanted.items() if key in ROUTE}
    values = {key: value for key, value in wanted.items() if key not in ROUTE}
    engine = resolve_engine(chosen, catalog["engines"], catalog["engine"]) if chosen else catalog["engine"]
    message, after = dict(command="engine", name=engine), None
    if values:
        revision = selection.revision(selection.settings_path(engine, root))  # Refuses one without such settings.
        after = edit_audio(audio(engine, root), values, route(engine).mode)
        message.update(command="configure", root=str(root.resolve()), revision=revision, settings=asdict(after))
        selection.configure(engine, root, message)

    def write():
        reply = desk.recorder(message, 15)
        if reply.get("engine") != engine or after is not None and audio(engine, root) != after:
            raise RuntimeError("The recorder did not confirm this change. Check status.")
    return write


# What happens to the text.


def plan_pipeline(desk, wanted):
    """Post-processor and delivery are one selection, reviewed here and compared again when applied."""
    home, options = desk.home, desk.options
    name, method = home.preset(), None
    if "post_processor" in wanted:
        name = pick("post-processor", wanted["post_processor"], dict.fromkeys(["none", *home.processor_names()], ()))
        name = None if name == "none" else name
    if "delivery" in wanted:
        method = pick("delivery method", wanted["delivery"], dict.fromkeys(home.input_names(), ()))
    choice = choices.review(home, name, method)
    if "delivery" in wanted and choice["action"]:
        raise ValueError("The selected post-processor ends in a command, which owns delivery.")
    allow_luna = boolean(options.get("allow_luna", False)) or name == home.preset() and luna_approved(home)
    allow_action = boolean(options.get("allow_action", False))
    if choice["consent"] and not allow_luna:
        raise ValueError(f"This needs her approval, given as allow_luna. {choice['consent']}")
    if choice["action"] and not allow_action:
        raise ValueError("This post-processor runs a command instead of pasting. "
                         "It needs her approval, given as allow_action.")
    current = desk.recording().get("recording_plan") if boolean(options.get("current", False)) else None
    # Her approval covers the preview window that the disclosure describes, as in the menu.
    window = True if choice["editing"] == "preview" and boolean(options.get("allow_luna", False)) else None
    message = choices.command(home, choice, current=current, keep_delivery=method is None, separate_preview=window,
                              allow_luna=allow_luna, allow_action=allow_action)

    def write():
        try:
            result = desk.recorder(message, 12)
        except ConnectionRefusedError:
            result = choices.offline(home, message)
        return {key: result.get(key) for key in ("applied", "reason")}
    return write


def luna_approved(home):
    """Whether the active selection already has approval to send words to OpenAI."""
    name, stages = home.preset(), home.stages()
    if not stages or not isinstance(stages[0], Luna):
        return False
    try:
        home.check_luna(name, stages[0])
    except ValueError:
        return False
    return True


def live_editing(stages):
    """How Luna edits the words before the rest of these stages, or off."""
    if stages and isinstance(stages[0], Luna):
        return dict(mode=stages[0].mode, repairs=stages[0].repairs, context=stages[0].context)
    return dict(mode="off")


def active_editing(desk):
    now = live_editing(desk.home.stages())
    if now["mode"] != "off" and not luna_approved(desk.home):
        now["needs_approval"] = True  # A recording is refused until she selects it again.
    return now


def plan_editing(desk, wanted):
    raise ValueError("Live editing belongs to one post-processor. Change it with gruve_profile live_editing.")


def plan_history(desk, wanted):
    enabled = boolean(wanted["history"])

    def write():
        if desk.history.configure(desk.home, desk.runtime, enabled) != enabled:
            raise RuntimeError("The recorder did not confirm this change. Check status.")
    return write


# Reading text aloud belongs to the speech dispatcher, which has its own socket.


def speech(message, *, reply=75):
    return ask(runtime_folder(SPEECH), message, "read-aloud service", connect=2, reply=reply)


def roster(preferred=None):
    from ..speak.dispatch.__main__ import roster as known
    return known(offline=True, preferred=preferred)


def voices():
    """The dispatcher's state and the voices it can use. No provider is contacted."""
    status = speech({"command": "status"})
    return status, roster(status["choice"])


def choose_voice(choice, tweaks=None):
    """Select a voice. This stops playback, and loading a local voice can take a minute."""
    message = {"command": "choose", "choice": choice}
    if tweaks is not None:
        message["tweaks"] = tweaks
    result = speech(message)
    if result.get("choice") != choice or tweaks is not None and result.get("tweaks", {}).get(choice) != tweaks:
        raise RuntimeError("The read-aloud service did not confirm this voice. Check status.")
    return result


def read_tweak(key):
    def read(desk):
        status = desk.speech()
        if not status["choice"].startswith("local:"):
            raise ValueError("Only voices on this computer have this setting.")
        return status.get("tweaks", {}).get(status["choice"], {}).get(key)
    return read


def plan_voice(desk, wanted):
    status = desk.speech()
    choice = status["choice"]
    if "read_aloud_voice" in wanted:
        names = {key: (voice["name"], key.partition(":")[2], key.rpartition("_")[2])
                 for key, voice in desk.voices().items()}
        choice = pick("voice", wanted["read_aloud_voice"], names)
    tweaks = None
    edits = {key.removeprefix("read_aloud_"): value for key, value in wanted.items() if key != "read_aloud_voice"}
    if edits:
        if not choice.startswith("local:"):
            raise ValueError("Speed and initial silence apply only to voices on this computer, not to xAI.")
        tweaks = dict(status.get("tweaks", {}).get(choice, {}))
        for key, value in edits.items():
            if value is None:
                tweaks.pop(key, None)
            else:
                tweaks[key] = validate_parameter(key, value)
    return lambda: choose_voice(choice, tweaks) and None


# Switches.


def sounds(enabled=None):
    """Whether dictation sounds are on. Give true or false to change that."""
    def systemctl(*args):
        command = ["systemctl", "--user", *args, SOUNDS]
        refuse_in_test(*command)
        if testing():
            raise RuntimeError("Desktop services are disabled in tests")
        return subprocess.run(command, text=True, capture_output=True, stdin=subprocess.DEVNULL, timeout=20)

    if enabled is not None:
        result = systemctl("enable" if enabled else "disable", "--now")
        if result.returncode:
            raise RuntimeError(result.stderr.strip() or "Could not change dictation sounds")
    active = not systemctl("is-active").returncode
    if enabled is not None and active != enabled:
        raise RuntimeError("Dictation sounds did not change.")
    return active


def plan_sounds(desk, wanted):
    enabled = boolean(wanted["dictation_sounds"])
    return lambda: sounds(enabled) and None


def check_mark(path):
    if path.is_symlink() or (path.exists() and not path.is_file()):
        raise ValueError(f"Unexpected settings marker {path.name}.")


def mark(path, enabled):
    """A switch that is on while a file exists."""
    check_mark(path)
    if enabled:
        path.parent.mkdir(parents=True, mode=0o700, exist_ok=True)
        path.touch(mode=0o600)
    else:
        path.unlink(missing_ok=True)


def marked(name, about, place):
    """A switch kept as a marker file. `place` finds that file."""
    def plan(desk, wanted):
        enabled, path = boolean(wanted[name]), place(desk)
        check_mark(path)
        return lambda: mark(path, enabled)
    return Setting(name, about, lambda desk: place(desk).exists(), lambda desk: ON_OFF, plan)


def retry_marker(desk):
    from ..transcribe.retries import retry_paused_file
    return retry_paused_file()


# Read only.


def key_status(desk):
    if desk.home.root.resolve() != settings_folder().resolve():
        raise ValueError("API keys belong to the regular settings folder, not to this one.")
    return keys.availability()


def plan_keys(desk, wanted):
    raise ValueError("API keys are read only here. She enters a key herself on the keys page of the menu.")


@dataclass(frozen=True)
class Setting:
    name: str
    about: str
    read: Callable[[Desk], Any]
    allowed: Callable[[Desk], Any]
    # Validates without changing anything, and returns what makes the change. Settings that share
    # this function are changed together, in one call.
    plan: Callable[[Desk, dict], Callable[[], dict | None]]


def span(low, high, unit="", null=None):
    result = {"from": low, "to": high}
    if unit:
        result["unit"] = unit
    if null:
        result["null"] = null
    return lambda desk: result


def from_audio(name):
    def read(desk):
        settings = desk.audio()
        if name in CUTS and not isinstance(settings, Segmentation):
            raise ValueError(f"Only in {SEGMENTED} mode.")
        if settings is None:
            raise ValueError("This engine manages its own audio settings.")
        return getattr(settings if name in CUTS else capture_of(settings), name)
    return read


def heard(name, about, allowed):
    return Setting(name, about, from_audio(name), allowed, plan_recognition)


def routed(name, about, allowed):
    read = (lambda desk: desk.recording()["engine"]) if name == "engine" else lambda desk: getattr(desk.route(), name)
    return Setting(name, about, read, allowed, plan_recognition)


def available(desk):
    return providers(desk.catalog()["engines"])


def modes_now(desk):
    return list(available(desk).get(desk.route().provider, {"modes": {}})["modes"])


def models_now(desk):
    now = desk.route()
    return available(desk).get(now.provider, {"modes": {}})["modes"].get(now.mode, {})


# The order in which changes are made. What another program can refuse comes first, so that a refusal
# leaves as little as possible half done.
SETTINGS = {item.name: item for item in (
    routed("provider", "Who turns speech into text. Lists the modes and models of each. "
           "Changing it keeps the mode and model if the new provider has them.", available),
    routed("mode", "After stop: text comes when she stops. Segmented: pieces are transcribed at her pauses. "
           "Streaming: words arrive while she speaks. Allowed values are for the current provider.", modes_now),
    routed("model", "The recognition model. Allowed values are for the current provider and mode.", models_now),
    routed("engine", "The exact engine name. Normally set provider, mode and model instead.",
           lambda desk: desk.catalog()["engines"]),
    heard("detector", "Which speech detector removes silence. Streaming needs off.",
          lambda desk: ["silero", "earshot", "off"]),
    heard("threshold", "How sure Silero must be that it hears speech. Higher ignores more noise.", span(1, 99, "%")),
    heard("floor_db", "Ignore sound quieter than this.", span(-80, -10, "dBFS", "off")),
    heard("band_percent", "Least share of the sound in the voice range. 0 is off.", span(0, 95, "%")),
    heard("max_seconds", "Longest recording. 0 is unlimited.", span(0, 1209600, "s", "engine default")),
    heard("timeout", "How long recognition may take.", span(1, 600, "s", "engine default")),
    heard("soft", "Segmented: cut at the next pause after this long. At most hard.", span(1, 30, "s")),
    heard("hard", "Segmented: always cut by this long.", span(5, 30, "s")),
    heard("pause_db", "Segmented: sound below this level counts as a pause.",
          span(-80, -10, "dBFS", "find pauses with Earshot")),
    Setting("history", "Save dictations on this computer. Off keeps what is already saved.",
            lambda desk: desk.history.enabled(), lambda desk: ON_OFF, plan_history),
    Setting("post_processor", "The profile that edits dictated text before it is pasted. none pastes the words as heard.",
            lambda desk: desk.home.preset() or "none", lambda desk: ["none", *desk.home.processor_names()], plan_pipeline),
    Setting("live_editing", "Luna carries out her spoken corrections before the active post-processor runs. "
            "Read only here. Change it with gruve_profile live_editing.", active_editing,
            lambda desk: dict(mode=["off", "preview", "apply"], repairs=ON_OFF, context=ON_OFF), plan_editing),
    Setting("delivery", "How finished text gets into the focused window.",
            lambda desk: desk.home.input_method(), lambda desk: desk.home.input_names(), plan_pipeline),
    Setting("read_aloud_voice", "The voice that reads selected text aloud. Changing it stops playback. xai voices use the cloud.",
            lambda desk: desk.speech()["choice"],
            lambda desk: {key: voice["name"] for key, voice in desk.voices().items()}, plan_voice),
    *(Setting("read_aloud_" + key, about, read_tweak(key),
              span(*PARAMETERS[key][1:3], unit, "the voice's own default"), plan_voice)
      for key, about, unit in (
          ("speed", "How fast the current voice reads. Kept for each voice.", "times normal"),
          ("initial_silence", "Silence before the current voice starts. Kept for each voice.", "tokens"))),
    Setting("dictation_sounds", "Play sounds when dictation starts and stops.",
            lambda desk: sounds(), lambda desk: ON_OFF, plan_sounds),
    marked("retry_paused", "Hold failed transcriptions instead of retrying them.", retry_marker),
    marked("show_words", "Show words on screen while she speaks, from the next recording.",
           lambda desk: desk.home.root / "show-words"),
    marked("hide_last_preview", "Hide the last dictation on the menu's home page.",
           lambda desk: desk.home.root / "hide-last-preview"),
    Setting("api_keys", "Whether a key is stored for each provider. Read only.", key_status, lambda desk: None, plan_keys),
)}


def values(desk, names=None):
    """Current values, and why any of them cannot be read."""
    found, missing = {}, {}
    for name in names or SETTINGS:
        try:
            found[name] = SETTINGS[name].read(desk)
        except Exception as error:  # One absent service must not hide the other settings.
            missing[name] = str(error) or type(error).__name__
    return found, missing


def inventory(desk):
    """Every setting with its meaning, value and allowed values."""
    found, missing = values(desk)
    result = {}
    for name, setting in SETTINGS.items():
        entry = result[name] = dict(about=setting.about, value=found.get(name))
        if name in missing:
            entry["unavailable"] = missing[name]
        try:
            allowed = setting.allowed(desk)
        except Exception as error:
            entry.setdefault("unavailable", str(error) or type(error).__name__)
        else:
            if allowed is not None:
                entry["allowed"] = allowed
    return result


@dataclass
class Report:
    changed: list
    failed: list
    not_changed: list
    receipt: dict
    error: Exception | None = None


def change(desk, wanted):
    """Check every change first, then make them in order and stop at the first that fails.

    A mistake in any of them raises before anything is changed. A failure while changing does not
    raise: the report says which settings were changed, which failed and which were not attempted.
    """
    if not isinstance(wanted, dict) or not wanted:
        raise ValueError("Supply the settings to change, as names with values.")
    if unknown := [str(name) for name in wanted if name not in SETTINGS]:
        raise ValueError(f"Unknown setting {', '.join(unknown)}. Choose from {', '.join(SETTINGS)}.")
    groups = {}
    for name, setting in SETTINGS.items():
        if name in wanted:
            groups.setdefault(setting.plan, {})[name] = wanted[name]
    steps = []
    for plan, group in groups.items():
        try:
            steps.append((list(group), plan(desk, group)))
        except ValueError as error:
            if len(wanted) == 1:
                raise
            raise ValueError(f"Nothing was changed. {', '.join(group)}: {error}") from error
    report = Report([], [], [], {})
    for names, write in steps:
        if report.error:
            report.not_changed += names
            continue
        try:
            report.receipt.update(write() or {})
        except Exception as error:
            report.failed, report.error = names, error
        else:
            report.changed += names
    return report
