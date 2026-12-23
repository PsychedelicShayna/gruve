"""Resolve the focused X11 terminal to one foreground Neovim and its own RPC peer."""
import os
import socket
import stat
import struct
import subprocess
from pathlib import Path


def _output(*args):
    return subprocess.check_output(args, stdin=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                   timeout=2, text=True).strip()


def _process(pid):
    # /proc/stat fields following (comm): state, ppid, pgrp, session, tty_nr, tpgid.
    fields = Path(f'/proc/{pid}/stat').read_text().rsplit(')', 1)[1].split()
    return int(fields[1]), int(fields[4]), int(fields[2]) == int(fields[5])


def _in_window(pid, terminal, window):
    # Alacritty can host multiple windows in one process. Check the PTY's XID too.
    env = Path(f'/proc/{pid}/environ').read_bytes().split(b'\0')
    if not any(x == f'WINDOWID={window}'.encode() for x in env):
        return False
    _, tty, _ = _process(pid)
    while pid > 1 and tty:
        parent, ancestor_tty, _ = _process(pid)
        if parent == terminal:
            return tty == ancestor_tty
        pid = parent
    return False


def _pane(terminal, window):
    fmt = ('#{client_pid} #{pane_tty} #{pane_in_mode} #{client_key_table} '
           '#{client_control_mode} #{client_readonly} #{pane_input_off}|#{client_flags}')
    try:
        rows = _output('tmux', 'list-clients', '-F', fmt)
    except (FileNotFoundError, subprocess.CalledProcessError):
        return None
    matches = []
    for row in rows.splitlines():
        fields, _, flags = row.partition('|')
        pid, tty, mode, table, control, readonly, input_off = fields.split()
        pid = int(pid)
        if _in_window(pid, terminal, window) and _process(pid)[2]:
            if (mode != '0' or table != 'root' or control != '0' or readonly != '0'
                    or input_off != '0' or 'active-pane' in flags.split(',')):
                raise RuntimeError('tmux is not in normal pane mode')
            matches.append(os.stat(tty).st_rdev)
    if len(matches) > 1:
        raise RuntimeError('ambiguous tmux client')
    return matches[0] if matches else None


def _editors():
    for proc in Path('/proc').iterdir():
        if not proc.name.isdecimal():
            continue
        try:
            if proc.stat().st_uid == os.getuid() and (proc / 'exe').samefile('/usr/bin/nvim'):
                yield int(proc.name), _process(int(proc.name))
        except (FileNotFoundError, PermissionError, ProcessLookupError):
            continue


def focused():
    window = int(_output('xdotool', 'getactivewindow'))
    terminal = int(_output('xdotool', 'getwindowpid', str(window)))
    pane = _pane(terminal, window)
    matches = [pid for pid, (_, tty, foreground) in _editors()
               if foreground and tty and (tty == pane if pane else _in_window(pid, terminal, window))]
    if len(matches) != 1:
        raise RuntimeError('expected one focused foreground Neovim')
    return window, matches[0]


def _listeners(pid):
    sockets = set()
    for fd in Path(f'/proc/{pid}/fd').iterdir():
        try:
            link = os.readlink(fd)
        except FileNotFoundError:
            continue
        if link.startswith('socket:['):
            sockets.add(link[8:-1])
    for row in Path('/proc/net/unix').read_text().splitlines()[1:]:
        fields = row.split(maxsplit=7)
        if (len(fields) == 8 and fields[6] in sockets and fields[3] == '00010000'
                and fields[4] == '0001' and fields[7].startswith('/')):
            path = Path(fields[7])
            info = path.lstat()
            if stat.S_ISSOCK(info.st_mode) and info.st_uid == os.getuid():
                yield path


def connect(tui):
    # Modern nvim runs its server in a detached child of the foreground TUI.
    # Verify both processes: the kernel identifies the server; Lua checks the UI.
    listeners = [(pid, path) for pid, (parent, _, _) in _editors() if pid == tui or parent == tui
                 for path in _listeners(pid)]
    if len(listeners) != 1:
        raise RuntimeError('expected one Neovim RPC socket')
    pid, path = listeners[0]
    sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    try:
        sock.settimeout(3)
        sock.connect(str(path))
        peer, uid, _ = struct.unpack('3i', sock.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
        if peer != pid or uid != os.getuid():
            raise RuntimeError('unexpected Neovim RPC peer')
        return sock
    except BaseException:
        sock.close()
        raise


def rpc(sock, script, *args):
    import msgpack

    sock.sendall(msgpack.packb([0, 1, 'nvim_exec_lua', [script, args]], use_bin_type=True))
    unpacker = msgpack.Unpacker(raw=False, max_buffer_size=65536)
    while chunk := sock.recv(4096):
        unpacker.feed(chunk)
        for message in unpacker:
            if len(message) != 4 or message[:3] != [1, 1, None]:
                raise RuntimeError('Neovim refused action')
            return message[3]
    raise RuntimeError('Neovim disconnected')
