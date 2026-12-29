# Feeds

An experiment, switched off unless the canvas is started with `--feed NAME=PROGRAM`.

A feed is what other people or programs wrote: a group chat, the answers of an agent. The canvas shows it beside the
boards, one still page at a time, and rows of it can be copied to a board. A source is the program that prints the
messages. Each source here is a single file that needs nothing but [bun](https://bun.sh).

<!-- skeleton: the parts fill in the sections below. Each part writes only under its own headings. -->

## What the canvas keeps, and what it tells the assistant

Messages of a feed are kept in memory only, and only while the canvas runs. Nothing of a feed is written to the canvas
file, nothing of it is in the history that undo walks, and nothing of it is told to the assistant: it learns that a
chat is there and which row is pointed at, by its number, never what a row says or who wrote it.

That changes for a row the moment it is copied to a board. A copied row is a task like any other: it is saved with
the canvas, undo takes it back, and the assistant reads it with the next words said to it.

A source has no past of its own. It prints what it can see from the moment it is started; what was said before that,
or while the canvas was closed, is not there unless the source can fetch it. The header of a chat says since when
messages are kept, and a source that was started again leaves a row that says so.

## Writing a source

A source is any program that prints one JSON object per line on its standard output:

```json
{"id":"41","from":"Sam","text":"Budget by Friday","at":"2026-01-27T09:14:00+01:00"}
{"id":"41","gone":true}
```

- `id` names the message within the feed. The same `id` again replaces that message where it stands (an edited
  message). `{"id","gone":true}` withdraws it: the row keeps its place and loses its text.
- `from` is who wrote it and `text` what was written, both as plain text. Line breaks in `text` are kept.
- `at` is the wall time where the source runs, with its offset. The canvas shows it as written and converts nothing,
  so write the time of the machine and not UTC. Leave it out when it is not known; never invent one.
- A line longer than 64 KB is dropped before it is read, and so is a line that is none of the above. Cut a long text
  in the source and end it with "…", so that the message arrives at all.

The canvas starts the program without a shell, with its input closed, as `--feed NAME=PROGRAM ARGS`. The arguments
are split at spaces, so none of them can contain one. How the program ends tells the canvas what to do:

| Exit code | Meaning | The canvas |
| --- | --- | --- |
| 0 | finished: everything was printed | does not start it again |
| 2 | cannot run as set up (no token, a wrong argument, a file that is not there) | does not start it again; the chat says not connected |
| anything else | broke off | starts it again after a pause that grows, and notes a gap |

What a source writes to its standard error goes to the log of the canvas, for the person, and never to a model. Write
one sentence there when ending with 2, and never a token or the text of a message. A source that is started again
may print what it printed before: under the same ids nothing appears twice.

Keep a source a single file that imports nothing but what bun brings, and guard the program with
`if (import.meta.main)`, so that a test can import its functions. `check.js` is for those tests: `wrong(line)` is the
rule of the canvas for one line, and `run(file, args, { env, until })` runs a source with no environment but `PATH`
and what the test gives, and returns its `lines`, the `problems` (lines the canvas would drop), its exit `code` and
its `errors`. A test must never reach a real service: start a stand-in on `127.0.0.1`, or put a stand-in program first
on `PATH`, as `npi-session.test.js` does.

## played.js

```sh
gruve-canvas --feed demo=bun feeds/played.js feeds/fixtures/standup.jsonl
```

`played.js FILE [--pace MS]` prints the lines of a file and ends. It is for trying the canvas without an account and
for tests. With `--pace` it waits that many milliseconds between lines, so that messages arrive while one watches.
Every line is printed as written, also one the canvas will drop; empty lines are left out. It ends with 0, and with 2
when the file cannot be read. `fixtures/standup.jsonl` is a short conversation with a long message, a long address,
an edited message, a withdrawn one, one without a time, and text in several scripts.

## npi-session.js

```sh
npi sessions list --json            # the `path` of the session to watch
gruve-canvas --feed agent=bun feeds/npi-session.js /path/to/session.jsonl
```

`npi-session.js SESSION [--once] [--every MS] [--last N] [--from NAME]` shows what the assistant of one NeoPi session
answered. It reads the journal with `npi sessions read --json`, which takes no lease and changes nothing, so a session
that is at work can be watched. What the person said to that session is left out, and thinking and tool calls are not
in that reading at all.

**It follows the session.** The journal is read again every five seconds (`--every`): a new answer is a new row, an
answer whose text changed replaces its row, nothing comes twice. With `--once` it prints what is there and ends
with 0. It ends with 2 when no session is named, `npi` is not on `PATH`, or the journal cannot be read at the start; a
reading that fails later is said once in the log and tried again.

- Only the last 200 visible messages of the session are read (`--last`), and only from its latest compaction on.
- The sender is the title of the session, or `assistant` when it has none; `--from NAME` (one word) sets it.
- Times are written as the wall time of this machine. A message without a readable time has none.
- A journal of today names every message, and that name is the id. An old journal has no names: there the id is made
  from the time and the text of the message, so it stays the same from reading to reading, and an answer whose text
  changes would come as a new row. Open and continue such a session in NeoPi once to give it names.
- An answer that leaves the reading (another branch, a compaction) is not withdrawn: its row stays.
- An answer too long for one line is cut and ends with "…".

## telegram.js

<!-- outside: what the owner does (a bot, a group; the others see it join), what a bot cannot see -->

## irc.js

<!-- outside: server, nick and channel; nothing from before it joined -->
