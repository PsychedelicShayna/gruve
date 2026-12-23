// text.go — Text normalization and chunking for
// TTS. Takes raw input text, strips markdown artifacts, converts
// filesystem paths to speakable prose, and splits the result
// into chunks sized for koko's streaming synthesis.

package main

import (
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"unicode"
)

var (
	spaceRe = regexp.MustCompile(`\s+`)

	absolutePath = regexp.MustCompile(
		`/(?:[^\s'"<>` + "`" + `]+/)*[^\s'"<>` + "`" + `]+`,
	)
)

func rmBlankPieces(pieces ...string) []string {
	return slices.DeleteFunc(pieces, func(piece string) bool {
		return strings.TrimSpace(piece) == ""
	})
}

func isEndOfSentence(r rune) bool {
	switch r {
	case '.', '!', '?', ';', ':':
		return true
	default:
		return false
	}
}

// findBestCutPoint scans backwards from maxChars looking for a
// punctuation break (comma, semicolon, colon), then falls back
// to any whitespace break. If neither is found above softChars,
// it hard-cuts at maxChars.
func findBestCutPoint(runes []rune, softChars, maxChars int) int {
	var limit = min(maxChars, len(runes))

	// First pass: look for punctuation breaks.
	for i := limit - 1; i >= softChars; i-- {
		switch runes[i] {
		case ',', ';', ':':
			return i + 1
		}
	}

	// Second pass: look for whitespace breaks.
	for i := limit - 1; i >= softChars; i-- {
		if unicode.IsSpace(runes[i]) {
			return i + 1
		}
	}

	return limit
}

// makeFilenamePronounceable replaces underscores, hyphens, and
// dots with spaces so the TTS engine speaks them naturally
// ("config dot toml").
func makeFilenamePronounceable(name string) string {
	name = strings.NewReplacer(
		"_", " ",
		"-", " ",
		".", " dot ",
	).Replace(name)

	return spaceRe.ReplaceAllString(name, " ")
}

// makePathSpeakable converts an absolute filesystem path into
// TTS-friendly prose so that e.g.
// "/home/user/.config/foo/bar.toml" becomes "in your home
// directory, in .config, in a folder named foo, the file
// called bar dot toml".
func makePathSpeakable(path string) string {
	var home = homeDir()

	if strings.HasPrefix(path, home+"/") {
		rel := strings.TrimPrefix(path, home+"/")
		parts := strings.Split(rel, "/")

		if len(parts) == 1 {
			return "in your home directory, the file called " +
				makeFilenamePronounceable(parts[0])
		}

		if len(parts) >= 2 {
			dirs := parts[:len(parts)-1]
			file := parts[len(parts)-1]

			var builder strings.Builder
			builder.WriteString("in your home directory")

			for i, dir := range dirs {
				if i == len(dirs)-1 {
					builder.WriteString(", in a folder named ")
					builder.WriteString(dir)
				} else {
					builder.WriteString(", in ")
					builder.WriteString(dir)
				}
			}

			builder.WriteString(", the file called ")
			builder.WriteString(makeFilenamePronounceable(file))
			return builder.String()
		}
	}

	if strings.HasPrefix(path, "/tmp/") {
		return "in the temporary directory, the file called " +
			makeFilenamePronounceable(filepath.Base(path))
	}

	return path
}

// normalizeSpeechText strips markdown-style punctuation,
// replaces dashes and non-breaking spaces, optionally converts
// absolute paths into TTS-friendly prose, and collapses all
// whitespace into single spaces.
func normalizeSpeechText(input string, cfg TextConfig) string {
	// Strip configured drop characters (e.g. *, #, `).
	var replacerPairs = make([]string, 0, len(cfg.DropChars)*2)
	for _, s := range cfg.DropChars {
		replacerPairs = append(replacerPairs, s, "")
	}
	if len(replacerPairs) > 0 {
		input = strings.NewReplacer(replacerPairs...).Replace(input)
	}

	// Replace em-dash, en-dash, and non-breaking space.
	input = strings.ReplaceAll(input, "—", ".")
	input = strings.ReplaceAll(input, "–", " to ")
	input = strings.ReplaceAll(input, " ", " ")

	// Turn "/home/user/.config/foo/bar.toml" into spoken prose.
	if cfg.ReadablePaths {
		input = absolutePath.ReplaceAllStringFunc(
			input, makePathSpeakable,
		)
	}

	// Strip control characters, collapse newlines/tabs into
	// spaces.
	input = strings.Map(func(r rune) rune {
		if r == '\n' || r == '\t' {
			return ' '
		}
		if unicode.IsControl(r) {
			return -1
		}
		return r
	}, input)

	return strings.TrimSpace(spaceRe.ReplaceAllString(input, " "))
}

// splitAtSentenceEndings splits text at sentence-ending
// punctuation (.!?;:) that is followed by whitespace.
func splitAtSentenceEndings(text string) []string {
	var parts []string
	var start = 0
	var runes = []rune(text)

	for i, r := range runes {
		if !isEndOfSentence(r) {
			continue
		}

		end := i + 1

		// Only break if the punctuation is followed by whitespace
		// (or is at the end of the string), so we don't split
		// "v1.0" or URLs.
		if end < len(runes) && !unicode.IsSpace(runes[end]) {
			continue
		}

		part := strings.TrimSpace(string(runes[start:end]))
		if part != "" {
			parts = append(parts, part)
		}

		start = end
		for start < len(runes) && unicode.IsSpace(runes[start]) {
			start++
		}
	}

	if start < len(runes) {
		part := strings.TrimSpace(string(runes[start:]))
		if part != "" {
			parts = append(parts, part)
		}
	}

	return parts
}

// forceSplitOversizedPiece force-splits a single piece that
// exceeds maxChars, cutting at punctuation or whitespace
// boundaries when possible.
func forceSplitOversizedPiece(
	piece string,
	softChars, maxChars int,
) []string {
	var runes = []rune(strings.TrimSpace(piece))
	if len(runes) <= maxChars {
		return []string{string(runes)}
	}

	var out []string

	for len(runes) > maxChars {
		cut := findBestCutPoint(runes, softChars, maxChars)
		out = append(out, strings.TrimSpace(string(runes[:cut])))
		runes = []rune(strings.TrimSpace(string(runes[cut:])))
	}

	if len(runes) > 0 {
		out = append(out, string(runes))
	}

	return out
}

// splitSpeechText breaks normalized text into chunks that respect
// softChars (preferred max) and maxChars (hard max). Sentences
// are kept together when they fit within softChars; anything
// longer is force-split at punctuation or whitespace boundaries.
func splitSpeechText(text string, softChars, maxChars int) []string {
	if softChars <= 0 {
		softChars = 150
	}
	if maxChars <= softChars {
		maxChars = softChars * 2
	}

	var parts = splitAtSentenceEndings(text)
	var out = make([]string, 0, len(parts))
	var pending = ""

	for _, part := range parts {
		part = strings.TrimSpace(part)
		if part == "" {
			continue
		}

		// Try to accumulate sentences into one chunk up to
		// softChars.
		joined := strings.Join(
			rmBlankPieces(pending, part), " ",
		)
		candidate := strings.TrimSpace(joined)
		if len([]rune(candidate)) <= softChars {
			pending = candidate
			continue
		}

		// Candidate exceeds softChars — flush pending and
		// start fresh.
		if pending != "" {
			chunks := forceSplitOversizedPiece(
				pending, softChars, maxChars,
			)
			out = append(out, chunks...)
		}
		pending = part
	}

	if pending != "" {
		chunks := forceSplitOversizedPiece(
			pending, softChars, maxChars,
		)
		out = append(out, chunks...)
	}

	return out
}

// prepareSpeechText normalizes raw input text and splits it into
// chunks sized for koko's streaming synthesis (respecting
// soft/hard character limits).
func prepareSpeechText(input string, cfg TextConfig) []string {
	var text = normalizeSpeechText(input, cfg)
	if text == "" {
		return nil
	}
	return splitSpeechText(text, cfg.SoftChars, cfg.MaxChars)
}
