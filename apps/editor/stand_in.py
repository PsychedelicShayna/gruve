"""A language server for tests. It does what the text it is given tells it to.

Each `wrong` in a text is a problem, and `careless` is a mere warning. `settings` is a problem that
tells what the editor answered when it was asked for them. `crash` ends the server, `nonsense` makes
it write something that is no message, and `old` makes it answer about an earlier version.
"""
import json
import re
import sys

NAMES = (
    {'label': 'split', 'kind': 2, 'sortText': '1'}, {'label': 'splitlines', 'kind': 2, 'sortText': '3'},
    {'label': 'Splice', 'kind': 7, 'sortText': '2'}, {'label': 'strip', 'kind': 2, 'sortText': '4'},
    {'label': 'spliced', 'kind': 3, 'sortText': '0', 'additionalTextEdits': [{}]},
    {'label': 'splendid', 'kind': 3, 'sortText': '0', 'command': {'command': 'x'}},
    {'label': 'spl it', 'sortText': '0'},
)


def read():
    """The next message, or the end of this program when there is none."""
    size = 0
    while line := sys.stdin.buffer.readline().strip():
        size = int(line.split(b':')[1])
    if not size:
        sys.exit()
    return json.loads(sys.stdin.buffer.read(size))


def say(**message):
    """In pieces, as a pipe can deliver it too."""
    data = json.dumps(message).encode()
    for part in (b'Content-Length: %d\r\n' % len(data), b'\r\n' + data[:7], data[7:]):
        sys.stdout.buffer.write(part)
        sys.stdout.buffer.flush()


def measure(text):
    """Columns are counted as in the real protocol: a letter such as 🪐 takes two."""
    return len(text.encode('utf-16-le')) // 2


def check(address, version, text, settings):
    if 'crash' in text:
        sys.exit(1)
    if 'nonsense' in text:
        sys.stdout.buffer.write(b'hello\r\n\r\n')
        sys.stdout.buffer.flush()
    found = []
    for row, line in enumerate(text.split('\n')):
        for match in re.finditer('wrong|careless|settings', line):
            start, end = ({'line': row, 'character': measure(line[:column])} for column in match.span())
            found.append({'range': {'start': start, 'end': end}, 'severity': 2 if match[0] == 'careless' else 1,
                          'message': str(settings) if match[0] == 'settings' else f'{match[0]}\nas you see'})
    say(method='textDocument/publishDiagnostics', params={
        'uri': address, 'version': version - ('old' in text), 'diagnostics': found})


def main():
    settings = None
    while message := read():
        method, content = message.get('method'), message.get('params')
        if method == 'initialize':
            say(id=message['id'], result={})
        elif method == 'initialized':
            say(id='settings', method='workspace/configuration', params={'items': [{'section': 'python.analysis'}]})
        elif message.get('id') == 'settings':
            settings = message['result'][0]['extraPaths']
        elif method == 'textDocument/didOpen':
            document = content['textDocument']
            check(document['uri'], document['version'], document['text'], settings)
        elif method == 'textDocument/didChange':
            document = content['textDocument']
            check(document['uri'], document['version'], content['contentChanges'][0]['text'], settings)
        elif method == 'textDocument/completion':
            say(id=message['id'], result={'items': NAMES})


if __name__ == '__main__':
    main()
