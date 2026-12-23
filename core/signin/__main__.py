"""User-initiated enrollment; never reads another application's credentials."""
import argparse
import json
import sys
import time

from . import load, locked_store
from .xai import login


def main() -> int:
    parser = argparse.ArgumentParser(description="Independent xAI enrollment; stored with reversible obfuscation, not encryption")
    parser.add_argument("command", choices=("login", "status", "logout"))
    args = parser.parse_args()
    try:
        if args.command == "login":
            login()
        else:
            with locked_store() as path:
                if args.command == "logout":
                    path.unlink(missing_ok=True)
                    print("Local credentials removed; this does not revoke tokens at xAI.")
                elif not path.exists():
                    print(json.dumps({"enrolled": False}))
                else:
                    record = load(path)
                    print(json.dumps({"enrolled": True, "quarantined": bool(record.get("quarantined")), "access_expired": float(record.get("expires_at", 0)) <= time.time(), "store": str(path)}))
        return 0
    except KeyboardInterrupt:
        return 130
    except Exception as error:
        print(f"Authentication failed: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
