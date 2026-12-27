"""One provider WebSocket per recording. Only an acknowledged transcript can leave it."""
import argparse
import asyncio
import json
import logging
import sys

from . import xai
from .stream_protocol import ADAPTERS, ProtocolError
from .. import batch
from ..follow import FollowingProvider
from ...core.engines import STREAMING, models
from ...core.signin.keys import load_key

FRAME = 3200  # 100 ms of mono 16 kHz signed PCM16


def connection(url, authorization):
    # Keep websocket debug logs and cross-origin redirects away from the key.
    from websockets.asyncio.client import connect

    class Direct(connect):
        def process_redirect(self, exc):
            return exc

    return Direct(url, additional_headers={"Authorization": authorization},
                  logger=logging.Logger("gruve.streaming", logging.CRITICAL + 1),
                  proxy=None, compression=None, max_size=16 * 1024 * 1024,
                  open_timeout=10, close_timeout=1)


async def read(socket):
    event = json.loads(await socket.recv())
    if not isinstance(event, dict):
        raise ProtocolError("Expected a provider event")
    if event.get("error_code") is not None or event.get("type") in ("error", "Error"):
        code = event.get("error_code")
        detail = f" (code {code})" if type(code) is int else ""
        raise ProtocolError(f"Provider refused the audio stream{detail}. Check the model, sign-in and usage limits.")
    return event


async def exchange(socket, protocol, session, emit, *, model):
    """Drain the sender and reader together. A peer close is never a final."""
    closing = False

    async def receive_event():
        event = await read(socket)
        if not closing and protocol.commit_ack and event.get("type") == protocol.commit_ack:
            raise ProtocolError("Streaming committed audio before recording stopped")
        return event

    async with asyncio.timeout(12):
        if protocol.initial:
            await socket.send(protocol.initial)
        if protocol.ready:
            while True:
                event = await receive_event()
                if event.get("type") == protocol.ready:
                    reported = (event.get("configuration") or {}).get("speech_model")
                    if reported and reported != model:
                        session.warn(f"The streaming provider reported a different model for {model}")
                    break

    samples = 0

    def preview(text, state):
        emit({"type": "segment", "id": 1, "from": 0, "to": samples, "state": state, "text": text})

    async def send():
        nonlocal samples, closing
        pending = bytearray()
        clock = asyncio.get_running_loop().time
        next_frame = clock()
        async for data in session.audio(FRAME):
            pending.extend(data)
            while len(pending) >= FRAME:
                frame = bytes(pending[:FRAME])
                del pending[:FRAME]
                if protocol.paced:
                    # Keep at most two frames of catch-up credit when the
                    # connection or a send stalls. Never burst a long backlog.
                    await asyncio.sleep(max(0, next_frame - clock()))
                    next_frame = max(clock(), next_frame + .1)
                samples += FRAME // 2
                await socket.send(protocol.audio(frame))
        if len(pending) % 2:
            raise ProtocolError("Incomplete PCM sample")
        if pending:
            samples += len(pending) // 2
            await socket.send(protocol.audio(bytes(pending).ljust(FRAME, b"\0")))
        # Stop may land on speech. Supply acoustic context without counting
        # the padding as recorded samples or extending the user's archive.
        await socket.send(protocol.audio(bytes(FRAME * 2)))
        for i, control in enumerate(protocol.end):
            closing = i == len(protocol.end) - 1
            await socket.send(control)

    async def receive():
        while True:
            event = await receive_event()
            before = protocol.text
            if protocol.update(event):
                if not closing:
                    raise ProtocolError("Streaming ended before recording stopped")
                return protocol.text
            if protocol.text != before:
                preview(protocol.text, "pending")

    preview("", "listening")
    sender = asyncio.create_task(send())
    reader = asyncio.create_task(receive())
    try:
        done, _ = await asyncio.wait((sender, reader), return_when=asyncio.FIRST_COMPLETED)
        if reader in done:
            reader.result()  # Propagate a provider error even if the mic is still open.
        await sender
        # Follower.finish owns the stop deadline, including a late commit.
        text = await reader
        preview(text, "text")
        return text
    finally:
        sender.cancel()
        reader.cancel()
        await asyncio.gather(sender, reader, return_exceptions=True)
        emit({"type": "done"})


class Streaming(FollowingProvider):
    def __init__(self, provider, model, language="en"):
        if provider not in ADAPTERS or model not in models(provider, STREAMING):
            raise ValueError("Unsupported streaming model")
        self.provider = provider
        self.model = model
        self.language = language
        self.key = None

    def preflight(self):
        try:
            from websockets import __version__
            from websockets.asyncio.client import connect
            if int(__version__.split(".")[0]) < 15 or not hasattr(connect, "process_redirect"):
                raise ImportError
        except ImportError:
            raise RuntimeError("Streaming requires Python websockets 15 or newer") from None
        if self.provider == "xai":
            xai.preflight()
        else:
            self.key = load_key(self.provider)

    async def recognize(self, session, emit):
        protocol = ADAPTERS[self.provider](self.model, self.language)
        try:
            key = await asyncio.to_thread(xai.access_token) if self.provider == "xai" else self.key
            auth = key if self.provider == "assemblyai" else "Bearer " + key
            async with connection(protocol.url, auth) as socket:
                text = await exchange(socket, protocol, session, emit, model=self.model)
                session.ready(text)
                return text
        except ProtocolError:
            raise
        except Exception as error:
            # Provider error text, headers, and websocket tracebacks are private.
            status = getattr(getattr(error, "response", None), "status_code", None)
            detail = f" (HTTP {status})" if type(status) is int else ""
            code = getattr(getattr(error, "rcvd", None), "code", None)
            if type(code) is int:
                detail = f" (WebSocket {code})"
            raise RuntimeError(f"{self.model} stream failed before confirmation{detail}") from None

    def capture_warning(self):
        if self.session and self.session.done.is_set() and self.session.error:
            return "Stream disconnected. Recording continues locally. Stop to save the audio."

    def transcribe_recording(self, path, timeout, key, cleanup, language):
        # Never submit the audio as a second, differently priced batch request.
        return self.finish(timeout, cleanup)


def main():
    parser = argparse.ArgumentParser(add_help=False)
    parser.add_argument("--provider", choices=ADAPTERS, required=True)
    parser.add_argument("--model", required=True)
    parser.add_argument("--language", default="en")
    own, rest = parser.parse_known_args()
    try:
        provider = Streaming(**vars(own))
    except ValueError as error:
        parser.error(str(error))
    sys.argv[1:] = [*rest, "--language", own.language]
    return batch.main(provider)


if __name__ == "__main__":
    raise SystemExit(main())
