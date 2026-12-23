#!/bin/sh
# Stands in for NeoPi where a test needs a process. The model's name chooses the scene.
case "$*" in
*"--model locked"*)
    echo "Warning: something unrelated" >&2
    echo '{"type":"startup_error","code":"session_in_use","pid":4242,"sessionFile":"/nowhere/first.jsonl"}' >&2
    exit 1
    ;;
*"--model held"*)
    echo '{"type":"startup_error","code":"session_in_use","pid":0}' >&2
    exit 1
    ;;
*"--model silent"*) ;;
*"--model talkative"*)
    # More than a pipe holds. Without a reader, this never gets to the next line.
    i=0
    while [ $i -lt 4000 ]; do
        echo "line $i of a long complaint about nothing in particular" >&2
        i=$((i + 1))
    done
    echo '{"type":"ready"}'
    ;;
*"--model settings"*)
    echo "PI_AUTO_QA=$PI_AUTO_QA" >&2
    while [ $# -gt 0 ] && [ "$1" != --config ]; do shift; done
    cat "$2" >&2
    ;;
*"--model patient"*)
    echo "{\"type\":\"ready\",\"pid\":$$}"
    exec sleep 20
    ;;
*"--model broken"*)
    echo '{"type":"ready"}'
    echo '{"type":"rpc_chunk"}'
    echo '{"type":"agent_start"}'
    exec sleep 20
    ;;
*"--model arguments"*)
    for argument in "$@"; do echo "$argument" >&2; done
    ;;
esac
