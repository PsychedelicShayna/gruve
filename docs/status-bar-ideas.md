# Status-bar ideas — 2026-10-08

Ideas, not a specification.

## Baseline-relative activity

- Network upload and download: color-code deviation from a statistical baseline, rather than relying on the instantaneous byte-rate number. The existing CPU indicator already follows a moving range of activity; reuse that approach when implementing this.
- A possible additional representation: progress toward the next unit boundary (bytes → kilobytes → megabytes → gigabytes), since network rate has no fixed percentage ceiling. This is an idea to consider, not a selected formula.
- RAM and disk also need baseline-relative color indicators. A number viewed only when something matters gives no reference for whether activity increased or decreased since the last glance. RAM already has color coding, but should reflect the moving baseline too.
- CPU is the existing reference, not a requested implementation priority.

## Speech visibility

- Show that remote text-to-speech synthesis is ongoing, so the user does not have to infer progress from intermittent network downloads.
- Make synthesis failure visible. Today a failed request can leave the user waiting with no active playback and no obvious failure indicator.
- Distinguish synthesis/download from playback and from idle; a running voice daemon does not mean an active speech job.
