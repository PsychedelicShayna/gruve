"""Match the last finished recording to the steps on screen. Times are measured, never estimated."""


def names(step, owner, library):
    """What the recorder calls the steps behind one row."""
    kind = step["type"]
    if kind == "file":
        return [step["name"] if owner == step["name"] else f"{owner}/{step['name']}"]
    if kind == "preset":
        row = library.get(step["name"])
        if row and row["kind"] == "pipeline":
            return [info["name"] for info in row["step_info"]]
        return [step["name"]]
    return [kind]


def latest(entries, owner):
    return next((row for row in entries if row.get("preset") == owner and row.get("trace")), None)


def last_run(draft, owner, library, entries):
    """Milliseconds per draft step, None where the last recording did not run it, and their total."""
    row = latest(entries, owner)
    if not row:
        return [None]*len(draft.steps), None
    trace = [item for item in row["trace"] if item.get("outcome") != "skipped"]
    left = list(range(len(trace)))
    times = []
    for step in draft.steps:
        wanted = names(step, owner, library) if step["type"] != "luna" else []
        found = next((start for start in range(len(left)-len(wanted)+1)
                      if [trace[i]["name"] for i in left[start:start+len(wanted)]] == wanted), None) if wanted else None
        if found is None:
            times.append(None)
            continue
        times.append(sum(trace[i].get("ms", 0) for i in left[found:found+len(wanted)]))
        del left[found:found+len(wanted)]
    return times, sum(item.get("ms", 0) for item in trace)


def outcome(entries, owner, step, library):
    """One line for the details, including why a step did not count."""
    row = latest(entries, owner)
    if not row or step["type"] == "luna":
        return ""
    wanted = names(step, owner, library)
    items = [item for item in row["trace"] if item.get("name") in wanted]
    if not items:
        return ""
    failed = next((item for item in items if item.get("outcome") in ("failed", "empty")), None)
    if failed:
        return f"{failed.get('reason') or 'Did not finish'}. Your original words were used."
    if all(item.get("outcome") == "skipped" for item in items):
        return "Skipped, because an earlier step did not finish"
    return f"{sum(item.get('ms', 0) for item in items)/1000:.1f} s"
