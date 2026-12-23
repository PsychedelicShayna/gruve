#!/usr/bin/env bash
# Acceptance check for gruve-listen. See verify.py.
#   ./verify.sh                  # auto-find ./target/release/gruve-listen
#   ./verify.sh path/to/gruve-listen
exec python3 "$(dirname "$(readlink -f "$0")")/verify.py" "$@"
