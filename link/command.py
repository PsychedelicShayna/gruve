"""`gruve pair` and `gruve link`: run the phone receiver by GRUVE's own names."""
import argparse
import os
import sys
from ..core.process import installed


def receiver(arguments):
    """Replace this process with the receiver, so it owns the terminal and gets Ctrl+C itself."""
    program = installed('gruve-link', 'voiceportald', os.environ.get('XDG_BIN_HOME'))  # As in link/go/install.sh.
    try:
        os.execv(program, [str(program), *arguments])
    except OSError as error:
        raise SystemExit(f'gruve: cannot run {program}: {error.strerror}. Build and install it with link/go/install.sh.') from None


def pair(argv=None):
    parser = argparse.ArgumentParser(prog='gruve pair', description='Show a private code that connects one phone.')
    parser.add_argument('--name', help='label for the new phone')
    parser.add_argument('--host', help='numeric addresses to offer, separated by commas')
    parser.add_argument('--port', type=int, help='TCP port for pairing')
    parser.add_argument('--config', help='receiver settings, if not in the usual place')
    args = parser.parse_args(argv)
    options = {'-config': args.config, '-pair-name': args.name, '-pair-host': args.host, '-pair-port': args.port}
    receiver(['-pair', *(word for option, value in options.items() if value is not None for word in (option, str(value)))])


def main(argv=None):
    receiver(sys.argv[1:] if argv is None else argv)
