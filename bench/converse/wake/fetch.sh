#!/bin/sh
# fetch.sh DATA: downloads what sources.tsv lists into DATA/<folder>, four files at a time, and
# checks every hash. A file with the wrong hash is not kept. Archives are unpacked elsewhere.
set -eu
data=$1
list=$(dirname "$(readlink -f "$0")")/sources.tsv

fetch_one() {
    folder=$1 file=$2 want=$3 url=$4
    target=$data/$folder/$file
    # A file only gets this name once its hash was right.
    [ -e "$target" ] && return 0
    mkdir -p "$data/$folder"
    curl -sSL --fail --retry 5 --retry-delay 5 -C - -o "$target.part" "$url"
    got=$(sha256sum "$target.part" | cut -d' ' -f1)
    if [ "$got" != "$want" ]; then
        echo "WRONG HASH $file: $got" >&2
        rm "$target.part"
        return 1
    fi
    mv "$target.part" "$target"
    echo "ok $file"
}

if [ $# -gt 1 ]; then
    shift
    fetch_one "$@"
    exit
fi

grep -v '^#' "$list" | cut -f1-4 | xargs -P 4 -L 1 sh "$(readlink -f "$0")" "$data"
