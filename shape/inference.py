"""Filter authoring via the local, TLS-authenticated NeoProxy Responses API."""
import http.client
import json
import os
from pathlib import Path
import ssl

from ..core.signin.keys import load_key


def generate(instructions: str, prompt: str) -> str:
    return _request('gpt-6.3-astra', instructions, prompt, effort='medium')


def code(instructions: str, prompt: str) -> str:
    return _request('gpt-6.1-terra', instructions, prompt)


def _request(model: str, instructions: str, prompt: str, *, effort: str | None = None) -> str:
    body = {'model': f'neoproxy/codex/{model}', 'instructions': instructions, 'input': prompt,
            'service_tier': 'priority', 'stream': False, 'store': False}
    if effort:
        body['reasoning'] = {'effort': effort}
    headers = {'Authorization': 'Bearer ' + load_key('neoproxy'), 'Content-Type': 'application/json'}
    config = Path(os.environ.get('XDG_CONFIG_HOME') or Path.home() / '.config')
    try:
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
        context.load_verify_locations(cafile=config / 'neoproxy/tls/root-ca.crt')
        # Direct loopback connection: never follow redirects or inherit HTTP proxies.
        conn = http.client.HTTPSConnection('127.0.0.1', 8800, context=context, timeout=180)
        try:
            conn.request('POST', '/v1/responses', json.dumps(body).encode(), headers)
            response = conn.getresponse()
            if response.status != 200:
                raise RuntimeError(f'NeoProxy {model}: HTTP {response.status}')
            raw = response.read()
        finally:
            conn.close()
    except (OSError, http.client.HTTPException, ValueError):
        raise RuntimeError(f'NeoProxy {model}: local TLS connection failed') from None

    try:
        result = json.loads(raw)
        if result['status'] != 'completed' or not isinstance(result['output'], list):
            raise ValueError
        parts = []
        for item in result['output']:
            if item['type'] == 'reasoning':
                continue
            if item['type'] != 'message' or item['role'] != 'assistant':
                raise ValueError
            for part in item['content']:
                if part['type'] != 'output_text' or not isinstance(part['text'], str):
                    raise ValueError
                parts.append(part['text'])
        text = ''.join(parts)
        if not text.strip():
            raise ValueError
        return text
    except (ValueError, TypeError, KeyError, RecursionError):
        raise RuntimeError(f'NeoProxy {model}: expected a completed text response') from None
