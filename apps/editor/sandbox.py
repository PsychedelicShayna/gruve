"""The programs that the editor uses, each without network, home folder or files.

Neovim and the language server only ever see text that is handed to them. They are taken from
/usr/bin and nowhere else, so no program that happens to be on PATH can replace them.
"""
from pathlib import Path

BUBBLEWRAP, NEOVIM, PYRIGHT = (Path('/usr/bin') / name for name in ('bwrap', 'nvim', 'pyright-langserver'))
LIBRARIES = '/libraries'
MEMORY = 1 << 30  # A slip such as 999999ix can otherwise fill the computer's memory.


def enclose(*command, folder='/tmp', libraries=None, memory=None):
    """The command that runs another one shut in. Libraries, as {name: folder or file}, can be read there.

    One that does not exist is left out, so a text that imports it has a problem, and nothing else does.
    """
    limits = ['/usr/bin/prlimit', f'--as={memory}'] if memory else []
    visible = []
    for name, path in (libraries or {}).items():
        visible += ['--ro-bind-try', path, f'{LIBRARIES}/{name}']
    return [str(part) for part in (
        BUBBLEWRAP, '--unshare-all', '--die-with-parent', '--new-session', '--clearenv',
        '--setenv', 'PATH', '/usr/bin', '--setenv', 'HOME', '/tmp', '--setenv', 'LC_ALL', 'C.UTF-8',
        '--ro-bind', '/usr', '/usr', '--symlink', 'usr/lib', '/lib', '--symlink', 'usr/lib', '/lib64',
        '--symlink', 'usr/bin', '/bin', '--proc', '/proc', '--dev', '/dev', '--tmpfs', '/tmp',
        *visible, '--dir', folder, '--chdir', folder, *limits, *command)]


def find_missing(*programs):
    """The names of those that are not installed."""
    return [path.name for path in programs if not path.is_file()]
