#!/bin/sh
# Builds a single static Linux binary at ./out/voiceportald.
set -eu
cd "$(dirname "$0")"
mkdir -p out
CGO_ENABLED=0 go build -trimpath -buildvcs=false -ldflags='-s -w' -o out/voiceportald .
echo "built $(pwd)/out/voiceportald"
