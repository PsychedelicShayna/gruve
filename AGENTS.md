## Agent skills

### Issue tracker

Issues and specs live in GitHub Issues on `PsychedelicShayna/gruve`. See `docs/agents/issue-tracker.md`.

### Triage labels

Matt readiness labels and NeoPi house labels (`type`, `effort:*`, `priority:*`, `entangled`) are orthogonal layers. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: one `CONTEXT.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.

## When Shayna says "Revert"

One word, no questions: put the whole old system back. On their desktop run `gruve revert` (or `~/.local/bin/gruve-switch undo` if `gruve` is broken), check that dictation, voices, the status bar and the keys are the old ones again, and say so. If the phone app was replaced, put the old one back too; its steps are in `~/.local/lib/gruve/phone/REVERT.md` when that applies.

Finished work replaces what is live, with one way back. Do not leave it beside the old system as a command to run or a key to bind.
