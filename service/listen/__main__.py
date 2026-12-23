"""`gruve listen`: run the listener, and choose what happens with what it hears."""
import sys


def main():
    arguments = sys.argv[1:]
    if arguments[:1] == ["route"]:
        from .choose import main as run
        del arguments[0]
    else:
        from .session import main as run
    try:
        return run(arguments)
    except BrokenPipeError:
        return 141
    except Exception as exc:
        print(f"gruve listen: {exc}\n\nwhat you can try:\n  gruve listen --status\n"
              "  gruve listen route --list\n  gruve listen --write-default-config --force", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
