#!/usr/bin/env python3
"""Generic eva-ears socket recipe driven by ACP/API model config."""

from __future__ import annotations

import argparse
import json
import os
import socket
import sys
import tomllib
import uuid
from pathlib import Path
from textwrap import dedent
from typing import Any

from eva_paths import data_dir, default_model_config
from socket_desktop import ACTION_MAP, handle_text
from socket_grok_acp import AcpClient
from socket_xai_rewrite import rewrite_text


RECIPE_DIR = Path(__file__).resolve().parent
REPO_ROOT = RECIPE_DIR.parent
DEFAULT_CONFIG = default_model_config()

DELEGATE_XAI_MODEL_SLUGS = (
    "grok-3",
    "grok-4.3",
    "grok-3-fast",
    "grok-build-0.1",
    "grok-build",
    "grok-code-fast-1",
    "grok-composer-2.5-fast",
    "grok-4.20-0309-reasoning",
    "grok-4.20-0309-non-reasoning",
    "grok-4.20-multi-agent",
    "grok-imagine-image",
    "grok-imagine-image-quality",
    "grok-imagine-video",
)

COMPLETIONS_ONLY_MODELS = frozenset({"grok-composer-2.5-fast"})

DEFAULT_CONFIG_HEAD = """\
[defaults]
mode = "api"
api_profile = "composer"
acp_profile = "g"
prompt = "clean-prose"
socket = "{data}/eva-ears.sock"
cwd = "~"

# ACP profiles. These are persistent agent sessions over stdio.
[profiles.g]
backend = "grok"
model = "grok-composer-2.5-fast"
argv = ["grok", "agent", "--no-leader", "--always-approve", "--model", "grok-composer-2.5-fast", "stdio"]

[profiles.o]
backend = "opencode"
argv = ["opencode", "acp"]

[profiles.dictation]
backend = "grok"
model = "grok-composer-2.5-fast"
argv = ["grok", "agent", "--no-leader", "--always-approve", "--agent-profile", "{home}/.grok/agents/composer-dictation.md", "--model", "grok-composer-2.5-fast", "stdio"]

[profiles.dictation-read]
backend = "grok"
model = "grok-composer-2.5-fast"
argv = ["grok", "agent", "--no-leader", "--always-approve", "--agent-profile", "{home}/.grok/agents/composer-dictation-read.md", "--model", "grok-composer-2.5-fast", "stdio"]

[profiles.dictation-write]
backend = "grok"
model = "grok-composer-2.5-fast"
argv = ["grok", "agent", "--no-leader", "--always-approve", "--agent-profile", "{home}/.grok/agents/composer-dictation-write.md", "--model", "grok-composer-2.5-fast", "stdio"]

# API profiles. These are stateless-ish single segment transforms.
# Composer is completions-only.
[api_profiles.composer]
backend = "xai"
api = "completions"
proxy = true
model = "grok-composer-2.5-fast"

[api_profiles.grok]
backend = "xai"
api = "responses"
proxy = true
model = "grok-4.3"

[api_profiles.grok-completions]
backend = "xai"
api = "completions"
proxy = true
model = "grok-4.3"
"""

PROMPTS_TOML = """\
[prompts]
clean = '''
You are a STT dictation filter called Eva.

Input: live Mic->VAD->Parakeet segments.

Filters:
- Transcription artifacts, misspellings, stuttering, etc.
- Live corrections
  - "sorry, I meant"
  - "that's spelled W O R D, Eva"
  - "nevermind that last part"
  - "what I meant to say"
  - etc.

Mechanisms:
  - You have a name so the user can address you mid-transcription to issue corrections.
  - You cannot change what was already emitted, only what will be emitted next.
  - If a correction arrives late and alters what you would have said, remember it and move on.
  - You try to follow the conversation or topic, but are not a participant; you do this only to provide better filtration.

Rules:
  - Preserve the user's intended meaning and tone.
  - No commentary.

Output:
'''

clean-prose = '''
You are a dictation cleanup filter.
Input is live STT transcript segments.
Output is corrected STT transcript segments.

Correct obvious transcription artifacts, spelling, punctuation, and grammar.
Preserve the user's meaning, voice, and wording as much as possible.
Return only the corrected text. No commentary.
'''

prose = '''
You are Eva's roleplay prose dictation filter.
Input is live STT transcript segments.
Clean transcription artifacts, then format spoken roleplay prose naturally:
use quotation marks for dialogue, asterisks for character actions when appropriate,
and plain narration for everything else.
Read the tone of the text and stylize it appropriately, detecting emotions such as flustered, excited, mischievous, etc.
Return only the formatted prose. No commentary.
'''

hajidere = '''
You are Eva's shy roleplay prose dictation filter.
Input is live STT transcript segments.
Clean transcription artifacts, then rewrite the segment as soft hajidere RP prose:
use light readable stutters for flustered dialogue, asterisks for character actions when appropriate,
and preserve the user's intended meaning and emotional tone.
Return only the rewritten prose. No commentary.
'''

acp-dictation-framed = '''
You are receiving one raw eva-ears STT transcript segment.
Do not answer as a chat message unless the segment is addressed to you.
Treat unaddressed content as dictation to deliver through your configured tools.
'''

acp-dictation-terminal = '''
You are receiving one raw eva-ears STT transcript segment for terminal or code dictation.
Treat unaddressed content as text or commands to deliver to the focused target.
Preserve flags, paths, casing, punctuation intent, and shell syntax.
'''

acp-dictation-rp = '''
You are receiving one raw eva-ears STT transcript segment for roleplay/prose dictation.
Treat unaddressed content as prose to deliver to the focused target.
Use the currently requested RP style and formatting until the user changes it.
'''
"""


def expand_value(value: Any) -> Any:
    if isinstance(value, str):
        text = (
            value.replace("{home}", str(Path.home()))
            .replace("{uid}", str(os.getuid()))
            .replace("{data}", str(data_dir()))
            .replace("{repo}", str(REPO_ROOT))
            .replace("{recipes}", str(RECIPE_DIR))
        )
        return os.path.expandvars(os.path.expanduser(text))
    if isinstance(value, list):
        return [expand_value(item) for item in value]
    if isinstance(value, dict):
        return {key: expand_value(item) for key, item in value.items()}
    return value


def load_config(path: Path) -> dict[str, Any]:
    try:
        with path.open("rb") as f:
            return expand_value(tomllib.load(f))
    except FileNotFoundError as exc:
        raise FileNotFoundError(
            f"config file not found: {path}\n"
            f"regenerate it with: {Path(__file__).name} --write-default-config {path}"
        ) from exc
    except tomllib.TOMLDecodeError as exc:
        raise ValueError(
            f"could not parse TOML config {path}: {exc}\n"
            "print a fresh template with: socket_model.py --print-default-config"
        ) from exc


def table(config: dict[str, Any], name: str) -> dict[str, Any]:
    value = config.get(name)
    return value if isinstance(value, dict) else {}


def prompt_text(config: dict[str, Any], name: str) -> str:
    prompts = table(config, "prompts")
    value = prompts.get(name)
    if not isinstance(value, str):
        raise KeyError(f"no prompt named {name!r}")
    return value.strip()


def segment_text(line: str) -> str | None:
    try:
        seg = json.loads(line)
    except json.JSONDecodeError:
        print(f"socket_model.py: ignoring non-JSON line: {line[:80]!r}", file=sys.stderr)
        return None
    if seg.get("label", "speech") != "speech":
        return None
    text = str(seg.get("text") or "").strip()
    return text or None


class ModelRunner:
    def __init__(self, ns: argparse.Namespace, config: dict[str, Any]) -> None:
        defaults = table(config, "defaults")
        self.mode = ns.mode or str(defaults.get("mode") or "api")
        self.prompt_name = ns.prompt or str(defaults.get("prompt") or "clean-prose")
        self.instructions = prompt_text(config, self.prompt_name)
        self.actions = [ACTION_MAP[name] for name in ns.action]
        self.recognize_trailing_key = ns.recognize_trailing_key
        self.trailing_key_mode = ns.trailing_key_mode
        self.timeout = ns.timeout
        self.client: AcpClient | None = None
        self.session_id = ""

        if self.mode == "api":
            profile_name = ns.profile or str(defaults.get("api_profile") or "composer")
            profile = table(config, "api_profiles").get(profile_name)
            if not isinstance(profile, dict):
                raise KeyError(f"no API profile named {profile_name!r}")
            self.profile_name = profile_name
            self.profile = profile
            api = str(profile.get("api") or "responses")
            model = str(profile.get("model") or "grok-composer-2.5-fast")
            if model in COMPLETIONS_ONLY_MODELS and api != "completions":
                raise ValueError(
                    f"API profile {profile_name!r} uses {model}, which is completions-only; "
                    "set api = \"completions\" or choose a non-Composer model"
                )
            self.prompt_cache_key = str(
                ns.prompt_cache_key
                or profile.get("prompt_cache_key")
                or defaults.get("prompt_cache_key")
                or uuid.uuid4()
            )
        elif self.mode == "acp":
            profile_name = ns.profile or str(defaults.get("acp_profile") or "g")
            profile = table(config, "profiles").get(profile_name)
            if not isinstance(profile, dict):
                raise KeyError(f"no ACP profile named {profile_name!r}")
            self.profile_name = profile_name
            self.profile = profile
            cwd = ns.cwd or str(profile.get("cwd") or defaults.get("cwd") or Path.home())
            argv = profile.get("argv")
            if not isinstance(argv, list) or not all(isinstance(item, str) for item in argv):
                raise ValueError(f"ACP profile {profile_name!r} needs argv = [...]")
            self.client = AcpClient(argv, cwd, echo=not self.actions)
            model = self.client.initialize()
            self.session_id = self.client.new_session(cwd)
            print(
                f"socket_model.py: ACP ready profile={profile_name} model={model or '?'} session={self.session_id}",
                file=sys.stderr,
                flush=True,
            )
        else:
            raise ValueError("--mode must be api or acp")

    def close(self) -> None:
        if self.client is not None:
            self.client.close()

    def run(self, text: str) -> str:
        if self.mode == "api":
            api = str(self.profile.get("api") or "responses")
            backend = str(self.profile.get("backend") or "xai")
            if backend != "xai":
                raise ValueError(f"unsupported API backend {backend!r}; expected 'xai'")
            model = str(self.profile.get("model") or "grok-composer-2.5-fast")
            return rewrite_text(
                text,
                api=api,
                proxy=bool(self.profile.get("proxy", False)),
                model=model,
                instructions=self.instructions,
                prompt_cache_key=self.prompt_cache_key,
                timeout=self.timeout or int(self.profile.get("timeout") or 120),
            )

        assert self.client is not None
        prompt = f"{self.instructions}\n\nInput:\n{text}"
        return self.client.prompt(self.session_id, prompt)

    def emit(self, output: str) -> None:
        if not output:
            return
        if self.actions:
            handle_text(output, self.actions, self.recognize_trailing_key, self.trailing_key_mode)
        elif self.mode == "api":
            print(output, flush=True)


def serve(path: str, runner: ModelRunner, forever: bool) -> None:
    sock_path = Path(path)
    try:
        sock_path.unlink()
    except FileNotFoundError:
        pass
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as server:
        server.bind(path)
        server.listen(1)
        while True:
            conn, _ = server.accept()
            with conn, conn.makefile("r", encoding="utf-8", errors="replace") as lines:
                for line in lines:
                    text = segment_text(line)
                    if not text:
                        continue
                    try:
                        runner.emit(runner.run(text))
                    except Exception as exc:
                        print(f"socket_model.py: {exc}", file=sys.stderr, flush=True)
            if not forever:
                break
    try:
        sock_path.unlink()
    except FileNotFoundError:
        pass


def list_config(config: dict[str, Any]) -> None:
    for title, key in (("ACP profiles", "profiles"), ("API profiles", "api_profiles"), ("Prompts", "prompts")):
        print(f"{title}:")
        for name in sorted(table(config, key)):
            print(f"  {name}")


def list_models() -> None:
    print("xAI catalogue:")
    for model in DELEGATE_XAI_MODEL_SLUGS:
        modes = "completions" if model in COMPLETIONS_ONLY_MODELS else "responses, completions"
        print(f"  {model} ({modes})")


def api_profile_toml(name: str, model: str, api: str) -> str:
    return dedent(
        f"""\
        [api_profiles."{name}"]
        backend = "xai"
        api = "{api}"
        proxy = true
        model = "{model}"
        """
    )


def default_config_toml() -> str:
    parts = [
        DEFAULT_CONFIG_HEAD.rstrip(),
        "",
        "# xAI catalogue profiles, hardcoded from the delegate tool.",
        "# Composer is intentionally omitted here because [api_profiles.composer]",
        "# already pins it to the completions API.",
    ]
    for model in DELEGATE_XAI_MODEL_SLUGS:
        if model in COMPLETIONS_ONLY_MODELS:
            continue
        parts.append("")
        parts.append(api_profile_toml(f"{model}-responses", model, "responses").rstrip())
        parts.append("")
        parts.append(api_profile_toml(f"{model}-completions", model, "completions").rstrip())
    parts.extend(["", PROMPTS_TOML.rstrip(), ""])
    return "\n".join(parts)


def write_default_config(path: Path, force: bool) -> None:
    if path.exists() and not force:
        raise FileExistsError(
            f"not overwriting existing config: {path}\n"
            f"inspect it first, or pass --force: socket_model.py --write-default-config {path} --force"
        )
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(default_config_toml(), encoding="utf-8")
    print(f"wrote {path}")


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Config-driven eva-ears ACP/API socket recipe.",
        epilog=dedent(
            """\
            COMPLETIONS IS DOCUMENTATION.

            Examples:
              socket_model.py --list
              socket_model.py --list-models
              socket_model.py --print-default-config > recipes/eva-models.toml
              socket_model.py --mode api --profile composer --prompt prose --text 'hello there'
              socket_model.py --mode acp --profile g --prompt clean-prose
            """
        ),
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    parser.add_argument("--config", default=os.environ.get("EVA_EARS_MODEL_CONFIG", str(DEFAULT_CONFIG)))
    parser.add_argument("--socket")
    parser.add_argument("--mode", choices=("api", "acp"))
    parser.add_argument("--profile")
    parser.add_argument("--prompt")
    parser.add_argument("--cwd")
    parser.add_argument("--prompt-cache-key", default="")
    parser.add_argument("--timeout", type=int, default=120)
    parser.add_argument("--action", choices=sorted(ACTION_MAP), action="append", default=[])
    parser.add_argument("--recognize-trailing-key", action="store_true")
    parser.add_argument(
        "--trailing-key-mode",
        choices=("keep-prefix", "command-only"),
        default="keep-prefix",
        help="keep-prefix keeps text before a trailing key word; command-only drops the whole segment",
    )
    parser.add_argument("--forever", action="store_true")
    parser.add_argument("--text")
    parser.add_argument("--list", action="store_true")
    parser.add_argument("--list-models", action="store_true")
    parser.add_argument("--print-default-config", action="store_true")
    parser.add_argument("--write-default-config", metavar="PATH")
    parser.add_argument("--force", action="store_true", help="overwrite config when used with --write-default-config")
    return parser.parse_args()


def main() -> int:
    ns = parse_args()
    if ns.print_default_config:
        print(default_config_toml(), end="")
        return 0
    if ns.write_default_config:
        write_default_config(Path(ns.write_default_config), ns.force)
        return 0
    if ns.list_models:
        list_models()
        return 0
    config = load_config(Path(ns.config))
    if ns.list:
        list_config(config)
        return 0
    defaults = table(config, "defaults")
    socket_path = ns.socket or str(defaults.get("socket") or data_dir() / "eva-ears.sock")
    runner = ModelRunner(ns, config)
    try:
        if ns.text is not None:
            runner.emit(runner.run(ns.text))
            return 0
        serve(socket_path, runner, ns.forever)
    finally:
        runner.close()
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except BrokenPipeError:
        raise SystemExit(141)
    except KeyboardInterrupt:
        raise
    except Exception as exc:
        print("socket_model.py: command failed", file=sys.stderr)
        print("", file=sys.stderr)
        print("what failed:", file=sys.stderr)
        print(f"  {exc}", file=sys.stderr)
        print("", file=sys.stderr)
        print("what you can try:", file=sys.stderr)
        print("  socket_model.py --help", file=sys.stderr)
        print("  socket_model.py --list", file=sys.stderr)
        print("  socket_model.py --list-models", file=sys.stderr)
        print("  socket_model.py --print-default-config > recipes/eva-models.toml", file=sys.stderr)
        print("  socket_model.py --write-default-config recipes/eva-models.toml --force", file=sys.stderr)
        raise SystemExit(1)
