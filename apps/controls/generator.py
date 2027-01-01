"""Build a graph by saying what it should do. A NeoPi process edits the graph file, and the canvas follows it.

NeoPi runs in RPC mode with only its file tools, in a folder of its own with a copy of the graph. The
post-processor that dictation uses is not touched until the person presses Save. One process is kept
for each graph, so that the next request can say "now do this".
"""
from __future__ import annotations

from dataclasses import dataclass
from hashlib import sha256
import json
import os
from pathlib import Path
import shutil

from PySide6.QtCore import QObject, QProcess, QTimer, Signal

FULL = ("off", "low", "medium", "high", "xhigh", "max")
MUSE = ("off", "minimal", "low", "medium", "high", "xhigh")
SHORT = ("off", "low", "high", "max")
FAST_MODE = (("Fast", "fast"),)        # Switched on in the session.
FAST_MODEL = (("Fast", "-fast"),)      # A model of its own, by the end of its name.


@dataclass(frozen=True)
class Model:
    title: str
    selector: str               # The provider and the model, as NeoPi names them.
    efforts: tuple = FULL
    speeds: tuple = ()          # (title, how), besides the normal one.
    long: bool = False          # It also exists with a 900k context.


# A short list. NeoPi knows thousands of models, which is too many to choose from.
MODELS = (
    Model("GPT-6.3 Astra", "openai-codex/gpt-6.3-astra", speeds=FAST_MODEL, long=True),
    Model("GPT-6.2 Sol", "openai-codex/gpt-6.2-sol", speeds=FAST_MODEL + (("Ultrafast", "-ultra"),), long=True),
    Model("GPT-6.1 Terra", "openai-codex/gpt-6.1-terra", speeds=FAST_MODEL, long=True),
    Model("GPT-6 Luna", "openai-codex/gpt-6-luna", speeds=FAST_MODEL, long=True),
    Model("GPT-5.6 Luna", "openai-codex/gpt-5.6-luna", speeds=FAST_MODEL, long=True),
    Model("Opus 5.6", "anthropic/claude-opus-5-6", speeds=FAST_MODE),
    Model("Opus 5.5", "anthropic/claude-opus-5-5", speeds=FAST_MODE),
    Model("Sonnet 5.5", "anthropic/claude-sonnet-5-5", speeds=FAST_MODE),
    Model("Haiku 5.5", "anthropic/claude-haiku-5-5", speeds=FAST_MODE),
    Model("DeepSeek V4.1 Flash", "opencode-go/deepseek-v4.1-flash", SHORT, FAST_MODEL),
    Model("GLM 5.4", "opencode-go/glm-5.4", MUSE),
    Model("GLM 5.3 Flash", "opencode-go/glm-5.3-flash", SHORT),
    Model("GLM 5.3 · Z.ai", "zai/glm-5.3", SHORT),
    Model("Qwen 4 Max", "opencode-go/qwen4-max", ("off", "minimal", "low", "medium", "high")),
    Model("Kimi K3.2 Flash", "opencode-go/kimi-k3.2-flash", SHORT),
    Model("MiMo 2.6 Flash", "opencode-go/mimo-v2.6-flash", ("off", "low", "medium", "high")),
    Model("Muse Ember 1.1", "neoproxy/meta/muse-ember-1.1", MUSE + ("max",)),
    Model("Muse Wonder Full Contrib.", "neoproxy/meta/muse-wonder-full-1.0-contributor", MUSE),
    Model("Muse Spark 1.3 Contrib.", "neoproxy/meta/muse-spark-1.3-contributor", MUSE),
    Model("GPT-5.6 Sol · API", "openai/gpt-5.6-sol", speeds=FAST_MODE),
    Model("GPT-5.6 Terra · API", "openai/gpt-5.6-terra", speeds=FAST_MODE),
    Model("GPT-5.6 Luna · API", "openai/gpt-5.6-luna", speeds=FAST_MODE),
    Model("GPT-5.5 · API", "openai/gpt-5.5", ("off", "low", "medium", "high", "xhigh"), FAST_MODE),
)


@dataclass(frozen=True)
class Choice:
    """What was picked in the boxes."""
    model: Model
    effort: str = "medium"
    speed: str = ""         # "", "fast", "-fast" or "-ultra".
    long: bool = False

    def selector(self):
        suffix = self.speed if self.speed.startswith("-") else ""
        return self.model.selector + suffix + ("-900k" if self.long and self.model.long else "")


RULES = """You build and change a GRUVE post-processor: a graph of nodes that takes the words a person dictated and does \
something with them. The person is looking at the graph on a canvas that redraws itself every time you save the file.

The graph is the file {name} in the current folder. It is Coconut. Read it, then edit it. The person may have changed \
it since your last turn, so read it again each time.

Rules:
- Change only what was asked. Keep the names of nodes that stay, because their places on the canvas go with them.
- Keep the function's name and parameters unless asked to change the inputs.
- The file holds only an import line and one function made of node calls: assignments, calls, `|>`, `|*>` and \
`node$(property=value)`. No other Python. A file with anything else cannot be drawn.
- Keep `from gruve.nodes import *`, and the `from gruve.nodes.mine import ...` line if one is there.
- Use only the nodes listed below. Put fixed text, prompts included, in the graph itself with the `text` node. Do not \
create other files.
- A model is called with an `endpoint` node wired into `ask`, `converse`, `rewrite` or `translate`. Copy the provider \
and model that the graph already uses unless asked for another.
- When you are done, say in one or two sentences what you changed. No code in the reply.

A graph looks like this:

from gruve.nodes import *

@node
def process(transcript: str) -> None:
    words = transcript |> strip
    provider = endpoint(provider=Provider.CODEX, model="gpt-6.2-sol", reasoning=Effort.LOW, tier=Tier.ULTRAFAST)
    instructions = text(value="Fix the spelling. Return only the text.")
    answer = (provider, words, instructions) |*> ask
    answer |> paste

Inputs come first, in order, as positional arguments or piped in. Properties are keyword arguments. `a |> node` \
passes one value; `(a, b) |*> node` passes several. A node with several outputs is read as `result.name`.

The nodes, as name, inputs -> outputs, then properties with their usual values:
"""


def reference(specs):
    """Every node the canvas knows, in a form short enough to send each time."""
    groups = {}
    for spec in specs.values():
        if not spec.lost:
            groups.setdefault(spec.group, []).append(spec)
    rows = []
    for group, members in groups.items():
        rows.append(f"\n## {group}")
        for spec in members:
            fields = []
            for field in spec.fields:
                value = getattr(field.default, "name", None)
                shown = f"{type(field.default).__name__}.{value}" if value else repr(field.default)
                options = [getattr(item, "name", str(item)) for item in field.choices if item is not None]
                fields.append(f"{field.name}={shown if field.default.__class__ is not object else '?'}"
                              + (f" [{', '.join(options)}]" if options else ""))
            about = spec.doc.split("\n")[0]
            rows.append(f"{spec.id} {spec.signature}" + (f" | {'; '.join(fields)}" if fields else "") + (f"  # {about}" if about else ""))
    return "\n".join(rows)


def instructions(name, specs):
    return RULES.format(name=name) + reference(specs)


def program():
    """The npi command, on the PATH or in ~/.local/bin, which a window started by systemd may not have there."""
    return os.environ.get("GRUVE_NPI") or shutil.which("npi") or shutil.which("npi", path=str(Path.home() / ".local/bin"))


def work_folder(graph_path):
    cache = Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache")
    return cache / "gruve/generate" / sha256(str(graph_path).encode()).hexdigest()[:12]


class Generator(QObject):
    said = Signal(str)          # What the agent is doing.
    drafted = Signal(str)       # The graph file has this text now.
    done = Signal(str, str)     # "completed", "aborted" or "error", and a sentence.

    def __init__(self, parent, graph_path, system):
        super().__init__(parent)
        self.folder = work_folder(graph_path)
        self.file = self.folder / graph_path.name
        self.system, self.process = system, None
        self.buffer, self.seen, self.reply, self.number, self.waiting = b"", "", "", 0, None
        self.watch = QTimer(self, interval=250)
        self.watch.timeout.connect(self.look)

    @property
    def busy(self):
        return self.waiting is not None

    def write(self, source):
        """Give the agent the graph as it is on the canvas now."""
        self.folder.mkdir(parents=True, exist_ok=True, mode=0o700)
        self.file.write_text(source, encoding="utf-8")
        self.seen = source

    def start(self):
        command = program()
        if command is None:
            raise RuntimeError("NeoPi is not installed: there is no npi command.")
        process = QProcess(self)
        process.setWorkingDirectory(str(self.folder))
        process.setStandardErrorFile(QProcess.nullDevice())
        process.readyReadStandardOutput.connect(self.read)
        process.finished.connect(lambda *_: self.stopped(process))
        process.errorOccurred.connect(lambda error: error == QProcess.FailedToStart and self.stopped(process))
        self.process, self.buffer = process, b""
        process.start(command, ["--mode", "rpc", "--no-ui", "--exit-with-parent", "--no-session", "--no-extensions",
                                "--no-skills", "--no-rules", "--no-context-files", "--no-mcp", "--no-lsp", "--no-title",
                                "--tools", "read,edit,write", "--auto-approve", "--cwd", str(self.folder),
                                "--system-prompt", self.system])
        self.send(type="set_event_filter", events=["message_end", "tool_execution_start"])

    def send(self, **command):
        self.number += 1
        command.setdefault("id", str(self.number))
        self.process.write((json.dumps(command) + "\n").encode())
        return command["id"]

    def ask(self, request, choice):
        """One turn. The graph file must have been written."""
        if self.process is None:
            self.start()
        provider, model = choice.selector().split("/", 1)
        self.send(type="set_model", provider=provider, modelId=model)
        self.send(type="set_thinking_level", level=choice.effort)
        self.send(type="set_fast_mode", enabled=choice.speed == "fast")
        self.reply = ""
        self.waiting = self.send(type="prompt", message=request)
        self.watch.start()
        self.said.emit("Thinking…")

    def abort(self):
        if self.busy:
            self.send(type="abort")
            self.said.emit("Stopping…")

    def look(self):
        try:
            text = self.file.read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError):
            return
        if text != self.seen:
            self.seen = text
            self.drafted.emit(text)

    def read(self):
        self.buffer += bytes(self.process.readAllStandardOutput())
        *lines, self.buffer = self.buffer.split(b"\n")
        for row in lines:
            try:
                frame = json.loads(row)
                self.hear(frame)
            except (ValueError, TypeError, KeyError, AttributeError):
                continue

    def hear(self, frame):
        kind = frame.get("type")
        if kind == "tool_execution_start":
            self.said.emit("Reading the graph…" if frame.get("toolName") == "read" else "Changing the graph…")
        elif kind == "message_end" and frame["message"].get("role") == "assistant":
            text = "".join(part.get("text", "") for part in frame["message"].get("content", ()) if part.get("type") == "text")
            self.reply = text.strip() or self.reply
        elif kind == "response" and not frame.get("success") and frame.get("command") in ("set_model", "prompt"):
            self.finish("error", str(frame.get("error")))
            if frame.get("command") == "set_model":
                self.close()  # The prompt is queued behind it and must not run on another model.
        elif kind == "prompt_result" and frame.get("id") == self.waiting:
            status = frame.get("status", "completed")
            error = (frame.get("error") or {}).get("message", "")
            self.finish(status, error if status == "error" else self.reply)

    def finish(self, status, message):
        if self.waiting is None:
            return
        self.waiting = None
        self.watch.stop()
        self.look()
        self.done.emit(status, message)

    def stopped(self, process):
        if process is self.process:
            self.process = None
            self.finish("error", "NeoPi stopped before it answered.")

    def close(self):
        process, self.process, self.waiting = self.process, None, None
        self.watch.stop()
        if process:
            process.closeWriteChannel()  # With --exit-with-parent that ends it.
            if not process.waitForFinished(1500):
                process.kill()
                process.waitForFinished(1500)
