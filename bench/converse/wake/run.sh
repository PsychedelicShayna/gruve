#!/bin/sh
# run.sh DATA BENCH SETTINGS FILE.s16...
# Spots in each file, four at a time and at low priority. Writes the hits to
# DATA/hits/SETTINGS/<folder of the file>/<file>.tsv
set -eu
data=$1 bench=$2 settings=$3
shift 3
export data bench settings

printf '%s\n' "$@" | xargs -P 4 -I FILE sh -c '
    # Without this, a run that was stopped would leave a file that looks finished.
    set -e
    folder=$data/hits/$settings/$(basename "$(dirname "FILE")")
    out=$folder/$(basename "FILE" .s16)
    mkdir -p "$folder"
    nice -n 10 "$bench" spot "$data/models" "$settings" "FILE" > "$out.part"
    mv "$out.part" "$out.tsv"
'
