"""Talk to a running service through its control socket: one JSON object per line."""
import json
import socket
import struct


def peer(sock):
    """The process id and user id at the other end, as the kernel knows them."""
    return struct.unpack('3i', sock.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))[:2]


def request(runtime, data, *, connect=10, reply=None):
    """Send one command and return its result.

    `reply` is how many seconds the answer may take. Without it there is no limit: engine and route
    timeouts belong to the dictation service, and together they can exceed any fixed limit here.
    """
    with socket.socket(socket.AF_UNIX) as sock:
        sock.settimeout(connect)
        sock.connect(str(runtime/'control.sock'))
        sock.settimeout(reply)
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
