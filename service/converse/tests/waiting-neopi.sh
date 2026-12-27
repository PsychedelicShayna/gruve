#!/bin/sh
# Stands in for NeoPi's program: it greets, says yes to everything, and does nothing. In `program`
# it notes which process it is.

echo $$ > program

find_text() {
    printf '%s\n' "$command" | grep -o "\"$1\":\"[^\"]*\"" | "$2" -n 1 | cut -d '"' -f 4
}

echo '{"type":"ready","capabilities":["abort_and_restore_queue"]}'
while read -r command; do
    # Between the two, a command can hold whole descriptions of tools.
    id=$(find_text id head)
    type=$(find_text type tail)
    data='{"dumpTools":[{"name":"bash"},{"name":"read"},{"name":"delegate"},{"name":"report"},{"name":"speak"}]}'
    echo "{\"type\":\"response\",\"id\":\"$id\",\"command\":\"$type\",\"success\":true,\"data\":$data}"
done
