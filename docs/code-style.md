# Code Style

This document encodes the author's coding preferences. It exists so
that any contributor — human or LLM — writes readable code from the
start instead of having it corrected after the fact.

The guiding belief: **code is read far more often than it is written.**
Optimize relentlessly for the reader. Trade a few extra keystrokes now
for never having to trampoline around a file to understand what you're
looking at later.

> If, by reading two or three functions with no other context, a
> stranger can tell what the program does and what kind of program it
> is — the code is doing its job.

These rules apply to all languages. Go-specific notes are called out
as such. Go's own conventions are *not* authoritative here; where they
conflict with readability, readability wins.

---

## 1. Naming

Names are the single highest-leverage readability tool. Spend them
generously.

### Name by intent, not by mechanism

Describe what a function *does for the caller*, not what it *is* or how
it works internally.

- `readablePath` → `makePathSpeakable`
  It produces TTS prose, not a "readable path." Five different LLMs
  guessed this one wrong from its signature alone — every one assumed
  filesystem display formatting (tilde-substitution, path cleanup).
  The name actively misled.
- `pronounceFilename` → `makeFilenamePronounceable`
  It *transforms* the name into something speakable; it doesn't
  pronounce anything.
- `isSentenceBreak` → `isEndOfSentence`
  Named for how it's actually used (detecting sentence ends), not a
  vague generic concept.
- `nonEmpty` → `rmBlankPieces`
  It filters a slice; it doesn't answer a yes/no question.
- `drainSignals` → `clearStaleSignals`
  "Drain" is the mechanism; "clear stale" is the intent.

A good name eliminates the need to read the body. If a reader must open
the function to learn what it returns, the name failed.

### Question-shaped names return booleans — nothing else

`isX`, `hasX`, `canX` promise a `bool`. If a function transforms or
filters data, give it a verb that names the transformation:

- `make…` — constructs or transforms (`makePathSpeakable`)
- `rm…` — removes or filters (`rmBlankPieces`)
- `find…` — locates and returns (`findBestCutPoint`)
- `build…` — assembles (`buildMic2TxtArgs`)
- `resolve…` — picks among options (`resolveInputText`)

### Names reflect usage, not isolated definition

How a function is called in *this* codebase informs its name more than
what it could theoretically do. `isSentenceBreak` became
`isEndOfSentence` because the one caller uses it to find sentence ends.

### Prefer verbose over terse, always

A name that takes two extra seconds to type saves twenty seconds every
time it's read. Long, self-describing names beat clever short ones.

### Single-letter names: only for ephemeral, obvious primitives

A single-letter name is allowed *only* when the variable is **all** of:
ephemeral, short-lived, extremely obvious, **and a core primitive type**
(string, int, float, rune, bool, byte…). The classic cases — a loop
counter `i`, a `rune` inside a tiny `strings.Map` closure — are fine:

```go
for i := limit - 1; i >= softChars; i-- { ... }

input = strings.Map(func(r rune) rune {
    if r == '\n' || r == '\t' {
        return ' '
    }
    return r
}, input)
```

The moment the variable is **not** a primitive — a struct, a slice, an
interface, anything with shape — it gets a name. That name may be a
short shorthand if the meaning is obvious (`str` for a string, `idx`
for an index, `builder` for a `strings.Builder`), but it is never a
bare letter:

```go
// no — a strings.Builder is a struct
var b strings.Builder

// yes
var builder strings.Builder
```

This is *not* an excuse for terseness (see "prefer verbose"). It just
acknowledges that `for i := …` is clearer than `for index := …` and
nobody wants `for (int index = 0; index < n; index++)`. When in doubt,
name it.

### Be precise about near-synonyms

"Blank" (whitespace-only, i.e. trimmed to `""`) is not "empty"
(`== ""`). If the code trims before comparing, the name says `Blank`,
not `Empty`.

### Watch for collisions with imported package names

A parameter named `values` sitting next to an imported `strings`
package is a smell — generic parameter names blur into the module
namespace and the reader second-guesses what's a variable and what's a
package. Name the parameter for what it holds (`pieces`, `parts`,
`fragments`).

### Reuse the file's existing vocabulary

If a file already speaks in terms of `part`, `chunk`, `candidate`, a
new helper should use those same words rather than introducing a
synonym. Consistency lets the reader carry one mental glossary.

---

## 2. Method receivers

**Every method receiver is named `self`.** Uniformly, across every type
in the codebase.

```go
func (self *Daemon) Stop(clear bool) { ... }
func (self *VoiceEngine) Restart(ctx context.Context) error { ... }
func (self *MPVPlayer) WritePCM(...) error { ... }
```

Rationale: `self` is a word you would never use for a local variable or
a parameter, so it can *never* be confused with one. Single-letter
receivers (`d`, `v`, `p`) force the reader to track which `d` is the
receiver and which is a local in any non-trivial method. (`this` would
be equally fine; the rule is consistency and unambiguity, not the
specific word — but pick one and never deviate.)

---

## 3. File organization

### One responsibility per file; name the file for it

Files are named after what they *do*, not after a library they wrap.
`stt.go` → `dictation.go`. `mpv_linux.go` → `player_linux.go`.
`text.go` → `tts_text_processor.go`. When a file accumulates two
distinct responsibilities, split it (e.g. `kokoro.go` became
`voice_engine.go` + `daemon.go`).

### Header comment block on every file

The first lines of every file are a comment block stating the file's
responsibilities, so a reader knows what they're in before reading any
code.

```go
// daemon.go — Daemon orchestrates voice engines, a shared
// playback queue, and an MPV player instance. It dispatches
// speak requests sequentially, manages per-utterance
// cancellation, and uses an epoch counter to invalidate stale
// queued requests after a /clear.

package main
```

### Declaration order within a file

1. **Imports.**
2. **Globals / package-level vars and consts**, immediately below the
   imports.
3. **Types**, grouped together near the top, each with its methods
   directly beneath it.
4. **Free functions** below the type definitions.

### Order functions callee-before-caller (C-style)

Even though many languages don't require forward declaration, order
functions as if they did: a function appears *above* the first function
that calls it. Reading top-to-bottom, you encounter every definition
before you encounter its use, and you never have to scroll down to find
out what something does. The entry point (`main`, the public API) lands
at the bottom.

---

## 4. Layout and whitespace

### Column limits

- **80 columns soft**, **120 hard.**
- **A tab counts as 4 columns**, not 1, when measuring. (Go indents with
  tabs; count accordingly — e.g. `expand -t 4` before measuring. Do not
  count raw bytes.)

### Breathing room between logical units

Put a blank line between blocks — including consecutive `if` error
checks. Each block becomes its own visual unit instead of a wall of
text.

```go
windowID, err := getActiveWindowID()
if err != nil {
    return err
}

windowData := []byte(windowID + "\n")
if err := os.WriteFile(state.WindowFile, windowData, 0600); err != nil {
    return err
}
```

### Separate upfront declarations from the first action

Variables a function sets up at the top, then uses later, are visually
separated from the first real work by a blank line.

### Wrap multi-line calls one argument per line

When a call would exceed the column limit, give each argument its own
line:

```go
ctx, stop := signal.NotifyContext(
    context.Background(),
    os.Interrupt, syscall.SIGTERM,
)
```

Extracting a named intermediate to break a long line is *also*
encouraged — it shortens the line and documents intent at once:

```go
windowData := []byte(windowID + "\n")
if err := os.WriteFile(state.WindowFile, windowData, 0600); err != nil {
```

### `var` for setup, `:=` for emergent logic

This is the rule for choosing between `var x = …` and `x := …`. It is
*not* about whether the value comes from a function call — it's about
the variable's role in the function.

Use **`var`** for **preamble / setup** variables — the scaffolding a
function needs to do its job:

- declared at (or near) the top, before the business logic begins
- foundational: the function would be nonsense without them
- a deterministic, constant-ish value
- pre-declared accumulators and scratch space (e.g.
  `var x, y, z float64` at the top of a 3D-math routine, filled in
  later)

This holds *even when the value comes from a function call* —
`var home = homeDir()` is setup, so it's `var`, not `:=`.

Use **`:=`** for **emergent logic** variables — things that arise
mid-flow as the business logic unfolds:

- "now grab this to do that, then take that to produce this"
- declared inside loops and conditionals, in the working body
- the kind of variable you reach for in the moment because you've
  just realized you need to store something *right here*

```go
func splitAtSentenceEndings(text string) []string {
    var parts []string          // accumulator — setup
    var start = 0               // foundational cursor — setup
    var runes = []rune(text)    // foundational input — setup

    for index, char := range runes {
        if !isEndOfSentence(char) {
            continue
        }

        end := index + 1        // emerges from the loop's logic — :=
        // ...
        part := strings.TrimSpace(string(runes[start:end])) // logic — :=
        // ...
    }
}
```

Group the setup `var`s together at the top, then a blank line before
the first action. For large multi-line declarations, a blank line
between each is fine too:

```go
func TestThing(t *testing.T) {
    var base = time.Date(2026, 6, 9, 12, 0, 0, 0, time.UTC)

    var state = clipboardState{ ... }

    // ... first action begins here
}
```

---

## 5. Data flow: think in pipelines

Favor a **linear, top-to-bottom transformation** of data over control-
flow that reaches sideways into shared mutable state.

The reader should be able to push each line onto a mental stack as an
immutable step and move on — never having to scroll back up because
"wait, did this get mutated over there?" No state leaking across scopes;
no line whose meaning only becomes clear after reading something thirty
lines below it.

This is the functional-pipeline ideal (Elixir `|>`, and the spirit of
Rust/Haskell/OCaml/F#/Scala data flow). The language need not have a
pipe operator — write *as if* the data flows through the code like a
pipe.

---

## 6. Language idioms (Go)

Prefer the more efficient / clearer standard-library option:

- `strings.CutPrefix(s, p)` over `strings.HasPrefix` + `strings.TrimPrefix`
  (one pass, returns the remainder directly).
- `strings.SplitSeq(s, sep)` over `strings.Split` when only iterating —
  it doesn't allocate the intermediate slice.

---

## 7. Comments and dead code

- Leave comments. Explain the non-obvious — the *why*, the sentinel
  values, the tricky loop. Don't narrate the obvious.
- Every file gets the header block (§3).
- When you find dead code or logic that makes no sense, **report it,
  don't silently delete it.** Surface it for review; the author decides.
