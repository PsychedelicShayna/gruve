"""Device enrollment and serialized refresh of this application's own token chain."""
from __future__ import annotations

import base64
from datetime import datetime
import http.client
import json
import os
from pathlib import Path
import time
from urllib.parse import urlencode

from . import load, locked_store, save
from ..paths import PACKAGE
from ..settings import config_path, load_config

SCOPE = "openid profile email offline_access api:access"


def application() -> tuple[str, str]:
    """The OAuth client and scope to sign in with, from [xai] in config.toml.

    GRUVE has no client registered at xAI and borrows nobody's, so there is no default.
    """
    settings = load_config(config_path()).get("xai", {})
    client = settings.get("client_id")
    if not isinstance(client, str) or not client:
        raise RuntimeError(f"Set client_id under [xai] in {config_path()} to sign in to xAI")
    return client, settings.get("scope", SCOPE)


class OAuthError(RuntimeError):
    def __init__(self, status: int, code: str):
        # Never copy server error descriptions: they may echo request credentials.
        super().__init__(f"xAI OAuth HTTP {status} ({code})")
        self.status = status
        self.code = code


def form_post(path: str, fields: dict) -> dict:
    connection = http.client.HTTPSConnection("auth.x.ai", timeout=30)
    try:
        connection.request("POST", path, urlencode(fields), {
            "Content-Type": "application/x-www-form-urlencoded",
            "Accept": "application/json", "User-Agent": "gruve/0.1",
        })
        response = connection.getresponse()
        raw = response.read(1048577)
        if len(raw) > 1048576:
            raise RuntimeError("Oversized OAuth response")
        try:
            result = json.loads(raw)
        except ValueError:
            raise OAuthError(response.status, "invalid_response") from None
        if not isinstance(result, dict):
            raise OAuthError(response.status, "invalid_response")
        if not 200 <= response.status < 300:
            code = result.get("error")
            known = {"authorization_pending", "slow_down", "expired_token", "access_denied", "invalid_grant", "invalid_client", "unauthorized_client", "temporarily_unavailable"}
            raise OAuthError(response.status, code if isinstance(code, str) and code in known else "request_failed")
        return result
    finally:
        connection.close()


def token_record(token: dict, client: str, previous: dict | None = None) -> dict:
    if not isinstance(token.get("access_token"), str) or not token["access_token"]:
        raise RuntimeError("xAI token response missing access_token")
    record = dict(previous or {})
    old_refresh = record.get("refresh_token")
    record.update(token)  # Preserve the entire response, including future provider fields.
    if not token.get("refresh_token") and old_refresh:
        record["refresh_token"] = old_refresh
    if not isinstance(record.get("refresh_token"), str) or not record["refresh_token"]:
        raise RuntimeError("xAI token response missing refresh_token")
    try:
        lifetime = float(token.get("expires_in", 3600))
        if not 0 < lifetime < 365 * 86400:
            lifetime = 3600
    except (ValueError, TypeError):
        lifetime = 3600
    record.update(expires_at=time.time() + lifetime, updated_at=time.time(), client_id=client)
    record.pop("quarantined", None)
    return record


def external_access_token() -> str | None:
    """Read an explicitly selected bearer without refreshing or copying its chain."""
    selected = os.environ.get("BNUUY_VOICE_ACCESS_TOKEN_FILE")
    if selected is None:
        return None
    try:
        if not selected:
            raise ValueError()
        record = json.loads(Path(selected).expanduser().read_text())
        if not isinstance(record, dict):
            raise ValueError()
        token = record.get("access_token")
        if token is None:
            # Some programs file their records under issuer and client, and call the bearer `key`.
            # Only the client in our own settings is read; never search other accounts/files.
            record = record[f"https://auth.x.ai::{application()[0]}"]
            token = record.get("key")
        if not isinstance(token, str) or not token.strip() or any(c.isspace() for c in token):
            raise ValueError()
        expirations = []
        expires_at = record.get("expires_at")
        if expires_at is not None:
            try:
                expirations.append(float(expires_at))
            except (ValueError, TypeError):
                stamp = datetime.fromisoformat(str(expires_at).replace("Z", "+00:00"))
                if stamp.tzinfo is None:
                    raise ValueError()
                expirations.append(stamp.timestamp())
        segments = token.split(".")
        if len(segments) == 3:
            # Decode expiration metadata only; this is not JWT verification.
            claims = json.loads(base64.urlsafe_b64decode(segments[1] + "=" * (-len(segments[1]) % 4)))
            if not isinstance(claims, dict):
                raise ValueError()
            if "exp" in claims:
                expirations.append(float(claims["exp"]))
        if any(not expiry > time.time() + 60 for expiry in expirations):
            raise RuntimeError("Selected access token is expired or expiring; refresh/login in its owning application or unset BNUUY_VOICE_ACCESS_TOKEN_FILE and enroll GRUVE")
        return token
    except RuntimeError:
        raise
    except Exception:
        # Do not include parser errors, source contents, or tokens in diagnostics.
        raise RuntimeError("Cannot read a valid access token from BNUUY_VOICE_ACCESS_TOKEN_FILE; no fallback or refresh attempted") from None


def access_token() -> str:
    selected = external_access_token()
    if selected is not None:
        return selected
    from .refresh_worker import token_from_store
    return token_from_store()


def _cached_token(record: dict) -> str | None:
    if record.get("quarantined"):
        raise RuntimeError(f"xAI enrollment expired; run PYTHONPATH={PACKAGE} python3 -m gruve.core.signin login")
    if record.get("access_token") and float(record.get("expires_at", 0)) > time.time() + 60:
        return record["access_token"]
    if not record.get("refresh_token"):
        raise RuntimeError("Missing xAI refresh token; re-enroll")
    return None


def _refresh_in_worker() -> None:
    """Only the detached refresh owner may rotate the independent token chain."""
    with locked_store(timeout=30) as path:
        record = load(path)
        if _cached_token(record) is not None:
            return
        try:
            # A refresh token only works for the client that got it.
            client = record.get("client_id") or application()[0]
            token = form_post("/oauth2/token", {
                "grant_type": "refresh_token", "client_id": client,
                "refresh_token": record["refresh_token"],
            })
        except OAuthError as error:
            if error.status != 429 and error.status < 500 and error.code != "temporarily_unavailable" and (error.code in {"invalid_grant", "invalid_client", "unauthorized_client"} or error.status in {400, 401, 403}):
                record["quarantined"] = True
                save(path, record)
            raise
        record = token_record(token, client, record)
        save(path, record)  # Rotation must reach disk before any caller uses the bearer.


def login() -> None:
    client, scope = application()
    with locked_store() as path:
        device = form_post("/oauth2/device/code", {"client_id": client, "scope": scope})
        if not all(isinstance(device.get(key), str) and device[key] for key in ("device_code", "user_code", "verification_uri")):
            raise RuntimeError("Incomplete xAI device authorization response")
        verification_uri = device.get("verification_uri_complete")
        if not isinstance(verification_uri, str) or not verification_uri:
            verification_uri = device["verification_uri"]
        print(f"Open {verification_uri} and enter code {device['user_code']}", flush=True)
        lifetime = float(device.get("expires_in", 900))
        interval = max(1.0, float(device.get("interval", 5)))
        deadline = time.monotonic() + lifetime
        while time.monotonic() < deadline:
            time.sleep(min(interval, max(0, deadline - time.monotonic())))
            if time.monotonic() >= deadline:
                break
            try:
                token = form_post("/oauth2/token", {
                    "grant_type": "urn:ietf:params:oauth:grant-type:device_code",
                    "client_id": client, "device_code": device["device_code"],
                })
            except OAuthError as error:
                if error.code == "authorization_pending":
                    continue
                if error.code == "slow_down":
                    interval += 5
                    continue
                raise
            record = token_record(token, client)
            record.setdefault("scope", scope)
            save(path, record)
            print(f"Enrolled independently; credentials stored at {path}. XOR/hex obfuscation is not encryption.")
            return
        raise RuntimeError("xAI device authorization timed out")
