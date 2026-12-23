#!/usr/bin/env bash
# Acceptance check for eva-ears. See verify.py.
#   ./verify.sh                  # auto-find ./target/release/eva-ears
#   ./verify.sh path/to/eva-ears
exec python3 "$(dirname "$(readlink -f "$0")")/verify.py" "$@"
