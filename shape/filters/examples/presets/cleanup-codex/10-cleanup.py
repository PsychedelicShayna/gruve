#!/usr/bin/env python3
"""Dictation cleanup through a language model. stdin: transcript. stdout: cleaned text.

Clone this preset directory and edit the settings below. The system prompt is
system-prompt.md beside this file; it is not executable, so the pipeline runner
skips it. Standard library only: no virtual environment or SDK required.
A nonzero exit or empty output makes GRUVE deliver the raw transcript.
"""
import json
import subprocess
import sys
import urllib.request
from pathlib import Path

# ---- settings -------------------------------------------------------------
# 'responses': OpenAI Responses API, streamed (the Codex/ChatGPT endpoint).
# 'chat':      OpenAI-compatible /v1/chat/completions (xAI, OpenRouter, local).
API = 'responses'
URL = 'https://chatgpt.com/backend-api/codex/responses'
MODEL = 'gpt-6-luna'
REASONING_EFFORT = 'low'  # Responses API only; None omits it.
# Prints a bearer token. npi owns the OAuth refresh, so ask it every time.
TOKEN_COMMAND = ['npi', 'token', 'openai-codex']
TIMEOUT = 60
# ---------------------------------------------------------------------------

PROMPT = (Path(__file__).resolve().parent / 'system-prompt.md').read_text()


def token():
    return subprocess.run(TOKEN_COMMAND, capture_output=True, text=True, check=True, timeout=30).stdout.strip()


def post(body, stream):
    request = urllib.request.Request(URL, json.dumps(body).encode(), {
        'Authorization': f'Bearer {token()}',
        'Content-Type': 'application/json',
        'Accept': 'text/event-stream' if stream else 'application/json',
    })
    return urllib.request.urlopen(request, timeout=TIMEOUT)


def responses(transcript):
    body = {'model': MODEL, 'instructions': PROMPT, 'stream': True, 'store': False,
            'input': [{'role': 'user', 'content': [{'type': 'input_text', 'text': transcript}]}]}
    if REASONING_EFFORT:
        body['reasoning'] = {'effort': REASONING_EFFORT}
    text = []
    with post(body, stream=True) as response:
        for line in response:
            if not line.startswith(b'data:'):
                continue
            try:
                event = json.loads(line[5:])
            except ValueError:
                continue
            if event.get('type') == 'response.output_text.delta':
                text.append(event['delta'])
            elif event.get('type') in ('response.failed', 'error'):
                raise RuntimeError(json.dumps(event)[:500])
    return ''.join(text)


def chat(transcript):
    body = {'model': MODEL, 'messages': [{'role': 'system', 'content': PROMPT}, {'role': 'user', 'content': transcript}]}
    with post(body, stream=False) as response:
        return json.load(response)['choices'][0]['message']['content']


def main():
    raw = sys.stdin.read().strip()
    if not raw:
        return 1
    cleaned = (responses if API == 'responses' else chat)(f'<transcript>\n{raw}\n</transcript>').strip()
    cleaned = cleaned.removeprefix('<transcript>').removesuffix('</transcript>').strip()
    if not cleaned:
        return 1
    sys.stdout.write(cleaned)
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
