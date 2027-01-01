"""Where NeoProxy is, and which certificate to believe when talking to it.

NeoProxy is a server on this computer that speaks the usual protocols and passes a request on to the
provider that has the model. The defaults fit one running here. To change them, write
`neoproxy.json` in GRUVE's settings folder:

    {"url": "https://127.0.0.1:8800/v1", "ca": "/home/you/.config/neoproxy/tls/root-ca.crt"}

Its key is saved like every other: `gruve keys set neoproxy`.
"""
from __future__ import annotations

from dataclasses import dataclass
import json
from pathlib import Path
import ssl

from ..core.paths import config_home, settings_folder

URL = "https://127.0.0.1:8800/v1"


@dataclass(frozen=True)
class Place:
    url: str        # Up to and including /v1.
    ca: Path        # The certificate authority of its HTTPS, when that file is there.


def place():
    try:
        saved = json.loads((settings_folder() / "neoproxy.json").read_text(encoding="utf-8"))
        url, ca = saved.get("url"), saved.get("ca")
    except (OSError, ValueError, AttributeError):
        url = ca = None
    url = url.rstrip("/") if isinstance(url, str) and url.startswith(("https://", "http://")) else URL
    return Place(url, Path(ca).expanduser() if isinstance(ca, str) and ca else config_home() / "neoproxy/tls/root-ca.crt")


def trust(url):
    """What to check a server's certificate against. Only NeoProxy's own address gets its authority."""
    here = place()
    if url.startswith(here.url + "/") and here.ca.is_file():
        return ssl.create_default_context(cafile=here.ca)
    return True
