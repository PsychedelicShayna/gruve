"""Talk to the running service through its control socket: one JSON object per line."""
import json
import socket


def request(runtime, data):
    with socket.socket(socket.AF_UNIX) as sock:
        sock.settimeout(10)
        sock.connect(str(runtime/'control.sock'))
        # Engine and route timeouts belong to the controller; a valid transform
        # plus destination can exceed any fixed client response deadline.
        # The read-only picker lookup must not block offline delivery choices.
        sock.settimeout(2 if data['command'] == 'engines' else None)
        sock.sendall((json.dumps(data)+'\n').encode())
        with sock.makefile('r') as stream:
            response = json.loads(stream.readline())
    if not response['ok']:
        raise RuntimeError(response['error'])
    return response['result']


def subscribe(runtime):
    with socket.socket(socket.AF_UNIX) as sock:
        sock.connect(str(runtime/'control.sock'))
        sock.sendall(b'{"command":"subscribe"}\n')
        with sock.makefile('r') as stream:
            for line in stream:
                print(line, end='', flush=True)
