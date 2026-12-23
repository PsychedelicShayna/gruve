"""The routes that can handle the listener's phrases, and which of them is chosen.

GRUVE's own are in routes/ beside this file; each names the module that receives the phrases. A
person can add or replace routes in the listener's data folder.
"""

from __future__ import annotations

import os
import sys
import tomllib
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from ...core.paths import listen_settings, listener_home as data_dir
from ...core.process import refuse_in_test


BUILT_IN = Path(__file__).with_name("routes")
META_KEYS = {"name", "title", "description", "group", "help"}


@dataclass(frozen=True)
class Route:
    route_id: str
    route_dir: Path
    config_path: Path
    name: str
    order: int
    group: str
    description: str
    entry: str
    module: str
    arguments: dict[str, Any]
    presets: dict[str, dict[str, Any]]


@dataclass(frozen=True)
class RouteChoice:
    route: Route
    preset: str
    label: str
    description: str


def routes_dir() -> Path:
    return data_dir() / "routes"


def active_link() -> Path:
    return routes_dir() / "active.toml"


def active_preset_path() -> Path:
    return routes_dir() / "active-preset"


def settings_path() -> Path:
    return listen_settings()


def expand(value: str) -> str:
    text = (
        value.replace("{data}", str(data_dir()))
        .replace("{routes}", str(routes_dir()))
        .replace("{home}", str(Path.home()))
    )
    return os.path.expandvars(os.path.expanduser(text))


def expand_path(value: str) -> Path:
    return Path(expand(value))


def load_toml(path: Path) -> dict[str, Any]:
    with path.open("rb") as f:
        data = tomllib.load(f)
    return data if isinstance(data, dict) else {}


def route_from_config(path: Path) -> Route:
    path = path.resolve()
    data = load_toml(path)
    route = data.get("route") if isinstance(data.get("route"), dict) else {}
    route_id = str(route.get("id") or path.parent.name)
    name = str(route.get("name") or route_id.replace("-", " ").title())
    order = int(route.get("order") or 1000)
    group = str(route.get("group") or "routes")
    description = str(route.get("description") or "")
    entry = str(route.get("entry") or "main.py")
    module = str(route.get("module") or "")
    arguments = data.get("arguments") if isinstance(data.get("arguments"), dict) else {}
    presets = data.get("presets") if isinstance(data.get("presets"), dict) else {}
    normalized_presets = {
        str(name): value
        for name, value in presets.items()
        if isinstance(value, dict)
    }
    return Route(
        route_id=route_id,
        route_dir=path.parent,
        config_path=path,
        name=name,
        order=order,
        group=group,
        description=description,
        entry=entry,
        module=module,
        arguments=arguments,
        presets=normalized_presets,
    )


def discover_routes() -> list[Route]:
    routes: dict[str, Route] = {}
    for config in [*sorted(BUILT_IN.glob("*.toml")), *sorted(routes_dir().glob("*/route.toml"))]:
        try:
            route = route_from_config(config)
        except Exception:
            continue
        routes[route.route_id] = route
    return sorted(routes.values(), key=lambda route: (route.order, route.group, route.name))


def route_choices(routes: list[Route] | None = None) -> list[RouteChoice]:
    out: list[RouteChoice] = []
    for route in routes or discover_routes():
        if route.presets:
            for preset, values in route.presets.items():
                label = str(values.get("name") or values.get("title") or preset.replace("-", " ").title())
                description = str(values.get("description") or route.description)
                out.append(RouteChoice(route, preset, label, description))
        else:
            out.append(RouteChoice(route, "default", route.name, route.description))
    return out


def find_choice(spec: str, choices: list[RouteChoice]) -> RouteChoice:
    """The choice named "route:preset", or the first preset of "route". A route without presets fits any."""
    route_id, _, preset = spec.partition(":")
    for choice in choices:
        if choice.route.route_id == route_id and (preset in ("", choice.preset) or not choice.route.presets):
            return choice
    available = ", ".join(f"{c.route.route_id}:{c.preset}" for c in choices)
    raise KeyError(f"no route {spec!r}; available: {available}")


def read_active_preset() -> str:
    try:
        value = active_preset_path().read_text(encoding="utf-8").strip()
    except FileNotFoundError:
        return "default"
    return value or "default"


def read_active_route() -> tuple[Route, str]:
    link = active_link()
    if not link.exists():
        ensure_active_route()
    chosen = route_from_config(link.resolve())
    # A route that a person has added since then under the same name takes the place of ours.
    return next((route for route in discover_routes() if route.route_id == chosen.route_id), chosen), read_active_preset()


def ensure_active_route(default_route: str = "dictation", default_preset: str = "paste") -> None:
    link = active_link()
    if link.exists():
        return
    routes = discover_routes()
    if link.is_symlink():  # The choice was made in a checkout that has been moved or removed.
        target = link.readlink()
        name = target.stem if target.stem != "route" else target.parent.name
        named = [route for route in routes if route.route_id == name] or [
            route for route in routes if route.config_path.name == "route.toml" and route.route_dir.name == name]
        if found := next(iter(named), None):
            return set_active_route(found, read_active_preset())
        print(f"the chosen route {target} is gone; using {default_route}:{default_preset}", file=sys.stderr, flush=True)
    if not routes:
        raise RuntimeError(f"no routes found in {routes_dir()}")
    selected = next((route for route in routes if route.route_id == default_route), routes[0])
    set_active_route(selected, default_preset if selected.presets else "default")


def set_active_route(route: Route, preset: str = "default") -> None:
    routes_dir().mkdir(parents=True, exist_ok=True)
    link = active_link()
    tmp = link.with_name(".active.toml.tmp")
    try:
        tmp.unlink()
    except FileNotFoundError:
        pass
    tmp.symlink_to(route.config_path)
    tmp.replace(link)
    active_preset_path().write_text(f"{preset}\n", encoding="utf-8")


def resolved_arguments(route: Route, preset: str) -> dict[str, Any]:
    args = {
        key: value
        for key, value in route.arguments.items()
        if key not in META_KEYS
    }
    if preset != "default" and preset in route.presets:
        args.update(
            {
                key: value
                for key, value in route.presets[preset].items()
                if key not in META_KEYS
            }
        )
    return args


def cli_name(key: str) -> str:
    return "--" + key.replace("_", "-")


def args_to_argv(arguments: dict[str, Any]) -> list[str]:
    argv: list[str] = []
    for key, value in arguments.items():
        if value is None or value is False:
            continue
        name = cli_name(key)
        if value is True:
            argv.append(name)
        elif isinstance(value, list):
            for item in value:
                rendered = expand(item) if isinstance(item, str) else str(item)
                argv.extend([name, rendered])
        else:
            rendered = expand(value) if isinstance(value, str) else str(value)
            argv.extend([name, rendered])
    return argv


def route_command(route: Route, preset: str, socket_path: Path) -> list[str]:
    if route.module:
        program = ["-P", "-m", route.module]
    else:
        script = route.route_dir / route.entry
        if not script.exists():
            raise FileNotFoundError(f"route entry does not exist: {script}")
        program = [str(script)]
    command = [
        sys.executable,
        *program,
        "--socket",
        str(socket_path),
        *args_to_argv(resolved_arguments(route, preset)),
    ]
    refuse_in_test(*command)
    return command
