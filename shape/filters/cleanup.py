"""Direct, one-shot cleanup for text filters. Only a complete answer may reach delivery."""

import http.client
import json
import os
import ssl
import sys
from pathlib import Path

from .prelude import unwrap_transcript
from ...core.signin.keys import load_key

MAX_INPUT = 256 * 1024
MAX_EVENT = 4 * 1024 * 1024
MAX_STREAM = 32 * 1024 * 1024


class CleanupError(RuntimeError):
    """Safe to show in a pipeline notice."""


def _request(provider, model, prompt, text, effort, thinking, tier):
    if provider == 'openai':
        return 'api.openai.com', '/v1/responses', {
            'Authorization': 'Bearer ' + load_key(provider), 'Accept': 'text/event-stream',
        }, {
            'model': model, 'instructions': prompt, 'input': [
                {'role': 'user', 'content': [{'type': 'input_text', 'text': text}]}],
            'stream': True, 'store': False, 'reasoning': {'effort': effort}, 'service_tier': tier,
        }
    if provider == 'anthropic':
        return 'api.anthropic.com', '/v1/messages', {
            'x-api-key': load_key(provider), 'anthropic-version': '2023-06-01',
        }, {
            'model': model, 'system': prompt, 'messages': [{'role': 'user', 'content': text}],
            'max_tokens': 16000, 'thinking': {'type': thinking}, 'output_config': {'effort': effort},
        }
    raise CleanupError('Unknown cleanup provider')


def _events(response):
    remaining = MAX_STREAM
    size = 0
    data = []
    while line := response.readline(MAX_EVENT + 1):
        remaining -= len(line)
        size += len(line)
        if remaining < 0 or size > MAX_EVENT:
            raise CleanupError('Oversize cleanup response')
        line = line.rstrip(b'\r\n')
        if line.startswith(b'data:'):
            data.append(line[5:].removeprefix(b' '))
        elif not line:
            if data:
                yield json.loads(b'\n'.join(data))
            size = 0
            data.clear()


def _openai(response):
    parts = []
    for event in _events(response):
        kind = event['type']
        if (kind in ('error', 'response.incomplete', 'response.failed')
                or kind.startswith('response.refusal.') or event.get('error')):
            break
        if kind == 'response.output_text.delta':
            parts.append(event['delta'])
        elif kind == 'response.completed':
            final = event['response']
            if final['status'] != 'completed' or final.get('error'):
                break
            delivered = ''.join(parts)
            if 'output' in final:
                # Repeated text in the final event lets us check for lost deltas.
                chunks = [block for item in final['output'] if item['type'] == 'message'
                          for block in item['content']]
                if (any(block['type'] != 'output_text' for block in chunks)
                        or ''.join(block['text'] for block in chunks) != delivered):
                    break
            return delivered
    raise CleanupError('Luna returned an incomplete answer')


def _anthropic(response):
    raw = response.read(MAX_EVENT + 1)
    if len(raw) <= MAX_EVENT:
        message = json.loads(raw)
        if message.get('stop_reason') == 'end_turn' and not message.get('error'):
            return ''.join(block['text'] for block in message['content'] if block['type'] == 'text')
    raise CleanupError('Haiku returned an incomplete answer')


def _connection(host):
    # OpenSSL loads hashed roots on demand. Use the system bundle on other hosts.
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    if os.path.isdir('/etc/ssl/certs') and any(name.endswith('.0') for name in os.listdir('/etc/ssl/certs')):
        context.load_verify_locations(capath='/etc/ssl/certs')
    else:
        context.load_default_certs()
    return http.client.HTTPSConnection(host, context=context, timeout=55)


def clean(text, *, provider, model, prompt, effort='low', thinking='disabled', tier='priority'):
    """Transform one transcript. Provider credentials never enter a script or command line."""
    if not text.strip() or not prompt.strip() or len(text.encode()) > MAX_INPUT:
        raise CleanupError('Check the input and cleanup instructions')
    try:
        host, path, headers, body = _request(
            provider, model, prompt, f'<transcript>\n{text.strip()}\n</transcript>', effort, thinking, tier)
        headers['Content-Type'] = 'application/json'
        connection = _connection(host)
        try:
            connection.request('POST', path, json.dumps(body, ensure_ascii=False).encode(), headers)
            with connection.getresponse() as response:
                if response.status != 200:
                    raise CleanupError(f'Cleanup failed (HTTP {response.status})')
                reply = _openai(response) if provider == 'openai' else _anthropic(response)
        finally:
            connection.close()
        cleaned = unwrap_transcript(reply)
        if not cleaned or '\x00' in cleaned:
            raise CleanupError('Empty or invalid cleanup answer')
        cleaned.encode('utf-8')
        return cleaned
    except CleanupError:
        raise
    except Exception:
        # Never show upstream bodies, source text or credential-bearing HTTP errors.
        raise CleanupError('Check the cleanup connection and the stored API key') from None


def instructions(script):
    return Path(script).resolve().with_name('system-prompt.md').read_text(encoding='utf-8')


def run(transform):
    """Adapt the same text-to-text function used by the Studio to stdin and stdout."""
    try:
        data = sys.stdin.buffer.read(MAX_INPUT + 1)
        if not data.strip() or len(data) > MAX_INPUT:
            return 1
        answer = transform(data.decode('utf-8'))
        sys.stdout.buffer.write(answer.encode('utf-8'))
        return 0
    except CleanupError as error:
        print(error, file=sys.stderr)
    except (OSError, UnicodeError):
        print('Check the filter input and system-prompt.md', file=sys.stderr)
    return 1
