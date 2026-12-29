"""Name what handles a recording and where its words go. These texts never quote a dictation."""

PROVIDERS = {"openai": "OpenAI", "anthropic": "Anthropic"}
EDITING = {"preview": "Preview", "apply": "Use edits"}
TOOLS = {"replace": "Replace", "prefix": "Add before", "suffix": "Add after", "trim": "Trim",
         "spaces": "Spaces", "lower": "Lowercase", "upper": "Uppercase"}
SPEAKING = ("starting", "connected", "recording")


def delivery_name(method):
    return {"ctrl-shift-v": "Ctrl + Shift + V", "ctrl-v": "Ctrl + V", "type": "Type the text"}.get(method, method)


def pipeline_name(name):
    if not name:
        return "Processing off"
    if name.endswith("/main.post.py"):
        return name.removesuffix("/main.post.py")
    if name.endswith(".post.py"):
        folder, _, stem = name.removesuffix(".post.py").rpartition("/")
        if folder and folder.rsplit("/", 1)[-1] == stem:
            return folder
    return name.removesuffix(".post.py")


def listener_busy(data):
    # A process engine can choose the pipeline for each phrase right up to delivery.
    return bool(data and not data.get("queue") and
                (data.get("state") not in ("idle", "error") or data.get("pipeline", "idle") not in ("idle", "error")))


def recording(data):
    """The take in front. Pin its id and start time in every request about it."""
    return data.get("recording_plan") or None


def joined(names):
    return " and ".join(filter(None, (", ".join(names[:-1]), names[-1]))) if names else ""


def known(steps):
    """Providers a step is known to use, in order and without repeats."""
    names = []
    for step in steps or ():
        if name := step.get("provider"):
            names.append(PROVIDERS.get(name, name))
        names.extend(step.get("providers", ()))
    return list(dict.fromkeys(names))


def custom(steps):
    """A program can contact anything. Never describe one as local."""
    return any(s["kind"] not in ("builtin", "provider", "luna") for s in steps or ())


def step_name(step, editing="off"):
    if step["kind"] == "luna":
        return "Luna · " + EDITING.get(editing, "On")
    if step.get("provider"):
        return f"{PROVIDERS.get(step['provider'], step['provider'])} · {step['model']}"
    return TOOLS.get(step["name"], step["name"].rpartition("/")[2])


def route(steps, editing="off"):
    return "  →  ".join(step_name(s, editing) for s in steps or ()) or "No steps"


def ending(plan):
    """Delivery follows the last step. A final command takes its place."""
    for step in plan.get("step_info", ()):
        if step["kind"] == "graph":
            return "Paste if requested"
        if step["kind"] == "function":
            return "No automatic paste"
    if plan.get("action"):
        return "Runs " + str(plan.get("delivery") or "its command").rpartition("/")[2]
    return delivery_name(plan.get("delivery") or "Unset")


def destination(steps):
    """A short column. Only built-in steps are known to stay on this computer."""
    names = known(steps)
    if names:
        return " + ".join(names) + (" + scripts" if custom(steps) else "")
    return "Your scripts" if custom(steps) else "Stays here" if steps else "No steps"


def disclosure(steps, before=None):
    """Say who receives the words, and what changes compared with the plan it replaces."""
    names, previous = known(steps), known(before)
    added = [n for n in names if n not in previous]
    dropped = [n for n in previous if n not in names]
    if before is not None and added and dropped:
        text = f"Its steps send your words to {joined(names)} instead of {joined(dropped)}."
    elif names:
        text = f"Its steps send your words to {joined(names)}."
    elif custom(steps):
        return "It runs your own scripts. GRUVE can’t tell where they send your words."
    else:
        text = "Every step runs on this computer." if steps else "It has no steps. Your words arrive as recognized."
        if before is not None and dropped:
            text += f" {joined(dropped)} no longer receives them from a step."
    return text + (" It also runs your own scripts, which can send them elsewhere." if custom(steps) else "")


def count(plan):
    return plan.get("step_count", len(plan.get("steps") or ()))


def progress(take):
    """How far this recording is, in the same step numbers as its timeline."""
    if take.get("delivering"):
        return "Its command is running" if take.get("action") else "Delivering"
    if take.get("can_insert"):
        return "Waiting for its window"
    if begun := take.get("begun", 0):
        return f"Step {begun} of {max(begun, count(take))} started"
    return "No step started yet"


def heading(take):
    return "Recording now" if take.get("state") in SPEAKING else "Finishing now"


def keeps(take, reason):
    """The recording in front stays as it is, and the recorder says why."""
    name = take.get("preset")
    return f"This recording {'keeps ' + name if name else 'stays unprocessed'}. {reason or ''}".strip()


def effect(choice, take, forecast):
    """The line above Apply. The recorder decides. Until it answers, promise nothing."""
    if not take:
        return "Used from your next recording."
    if not forecast:
        return "Checking whether this recording can still switch…"
    reason = forecast.get("reason") or ""
    if forecast["applied"] != "current":
        return keeps(take, reason)
    begun = (forecast.get("recording_plan") or take).get("begun", 0)
    if "phrase" in reason:
        return "Can switch from the next phrase. Earlier phrases keep their post-processor."
    if not begun:
        return "This recording can still switch."
    if begun >= count(choice):
        return "Its steps have started. This recording can still change how it is delivered."
    same = "Step 1 is" if begun == 1 else f"Steps 1 to {begun} are"
    return f"{same} the same. This recording can switch from step {begun + 1}."


def landing(name, take, result):
    """What actually happened, which can differ from the forecast by one started step."""
    subject = f"{name} handles" if name else "Processing is off for"
    if result["applied"] == "current":
        if "phrase" in (result.get("reason") or ""):
            return f"{subject} the next phrase and later recordings."
        begun = (result.get("recording_plan") or {}).get("begun", 0)
        return f"{subject} this recording" + (f" from step {begun + 1}" if begun and name else "") + " and later ones."
    text = f"{subject} your next recording" + ("." if name else " and later ones.")
    return f"{text} {keeps(take, result.get('reason'))}" if take else text
