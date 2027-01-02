package dev.shayna.voiceportal

/**
 * The keys of [KeyCatalog] as they lie on a keyboard, and what is printed on them. Rows contain wire
 * IDs, never Android key codes.
 */
internal object KeyRows {
    private fun row(letters: String) = letters.map { it - 'A' + 1 }

    /**
     * Rows of keys from the top, by section. Every key is in exactly one place. The main block is the
     * US layout, with Escape where Caps Lock would be. Symbols that need Shift have IDs of their own,
     * so they are two more rows under it. An empty row is a small gap.
     *
     * The right half of the keypad always moves the cursor. The left half types digits or does the
     * same, depending on Num Lock on the computer. For the computer these are different keys.
     */
    val sections: Map<String, List<List<Int>>> = linkedMapOf(
        "Main" to listOf(
            listOf(80) + (28..36) + listOf(27, 67, 83, 59),
            listOf(61) + row("QWERTYUIOP") + listOf(71, 72, 77),
            listOf(63) + row("ASDFGHJKL") + listOf(65, 78, 62),
            row("ZXCVBNM") + listOf(85, 68, 69),
            listOf(60, 64),
            emptyList(),
            listOf(81) + (89..96) + listOf(75, 76, 82, 84),
            listOf(73, 74, 70, 66, 79, 86, 87, 88)),
        "Navigation" to listOf(listOf(57, 49, 55), listOf(58, 50, 56), listOf(53), listOf(51, 54, 52)),
        "F1–F24" to ((37..48) + (97..108)).chunked(6),
        "Keypad" to listOf(
            listOf(120, 139, 138, 137, 142, 143),
            listOf(133, 134, 135, 136, 144, 148, 150),
            listOf(130, 131, 132, 146, 154, 147),
            listOf(127, 128, 129, 141, 145, 149, 151),
            listOf(126, 140, 152, 153)),
        "Media" to listOf(listOf(161, 158, 159, 162), listOf(164, 160, 163, 165), listOf(155, 156, 157, 166),
            listOf(168, 169, 171, 172), listOf(167, 170)),
        "Modifiers" to listOf(listOf(113, 114), listOf(109, 115, 111, 112, 116, 110), listOf(117, 118)),
        "System" to listOf(listOf(122, 123, 124), listOf(119, 121, 125)),
        "Browser" to (173..184).chunked(4),
    )

    // Sizes in units of one letter key. What is not listed is one unit wide and has no space before it.
    private val wide = mapOf(59 to 2f, 61 to 1.5f, 77 to 1.5f, 63 to 1.75f, 62 to 2.25f, 60 to 6.25f, 64 to 1.25f,
        126 to 2f, 152 to 2f, 113 to 3f, 114 to 3f, 117 to 3f, 118 to 3f)
    private val spaceBefore = mapOf(26 to 2.25f, 60 to 3.75f, 64 to 2.5f, 53 to 1f, 142 to .25f, 144 to .25f, 145 to .25f,
        146 to 1.25f, 152 to 1.25f, 170 to 2f)
    /** Numpad + and Enter reach over two rows. */
    private val tall = setOf(136, 141)
    private const val ROW_GAP = .3f

    /** A key at its place on the keyboard, in units of one letter key. */
    data class Place(val id: Int, val x: Float, val y: Float, val width: Float, val height: Float)

    fun places(rows: List<List<Int>>): List<Place> = buildList {
        var y = 0f
        for (row in rows) {
            var x = 0f
            for (id in row) {
                x += spaceBefore[id] ?: 0f
                val width = wide[id] ?: 1f
                add(Place(id, x, y, width, if (id in tall) 2f else 1f))
                x += width
            }
            y += if (row.isEmpty()) ROW_GAP else 1f
        }
    }

    fun sectionOf(id: Int): String? = sections.entries.firstOrNull { (_, rows) -> rows.any { id in it } }?.key

    /** What the keypad digits do while Num Lock is off. */
    val off = listOf("Insert","End","Down","PgDn","Left","Begin","Right","Home","Up","PgUp")
    private val arrows = mapOf("Left" to "←", "Right" to "→", "Up" to "↑", "Down" to "↓", "Insert" to "Ins")

    private val printed = mapOf(51 to "←", 52 to "→", 53 to "↑", 54 to "↓", 55 to "PgUp", 56 to "PgDn", 57 to "Ins", 58 to "Del",
        59 to "⌫", 62 to "⏎", 63 to "Esc",
        109 to "Ctrl", 110 to "Ctrl", 111 to "Alt", 112 to "Alt", 113 to "Shift", 114 to "Shift", 115 to "Super", 116 to "Super",
        122 to "Print", 143 to ",", 146 to "←", 147 to "→", 148 to "↑", 149 to "↓", 150 to "PgUp", 151 to "PgDn", 152 to "Ins", 153 to "Del",
        156 to "Vol −", 157 to "Vol +", 161 to "Prev", 162 to "Next", 166 to "Mic mute", 168 to "Bright −", 169 to "Bright +", 172 to "Wake",
        180 to "Web", 183 to "Computer")

    /** The large text on a key, as a keyboard has it. */
    fun legend(id: Int): String = printed[id] ?: listOf("Numpad ", "Browser ", "Media ").fold(KeyCatalog.label(id)) { text, group -> text.removePrefix(group) }

    /** IDs 65 to 96, in words that fit on a key. */
    private val punctuation = listOf("semicolon", "colon", "minus", "period", "slash", "bar", "bracket", "bracket", "brace", "brace",
        "paren", "paren", "backslash", "apostrophe", "quote", "backtick", "tilde", "underscore", "equals", "plus", "comma", "less",
        "greater", "question", "exclaim", "at", "hash", "dollar", "percent", "caret", "ampersand", "asterisk")
    private val longer = mapOf(67 to "minus, hyphen", 70 to "vertical bar", 71 to "left bracket", 72 to "right bracket", 73 to "left brace",
        74 to "right brace", 75 to "left parenthesis", 76 to "right parenthesis", 79 to "double quote", 86 to "less than",
        87 to "greater than", 88 to "question mark", 89 to "exclamation mark", 90 to "at sign", 91 to "hash, number sign")

    /** The small word under [legend], where the legend alone is easy to mistake. Mostly empty. */
    fun small(id: Int): String = when (id) {
        59 -> "Backspace"
        62 -> "Enter"
        in 65..96 -> punctuation[id - 65]
        109, 111, 113, 115 -> "left"
        110, 112, 114, 116 -> "right"
        in 126..135 -> off[id - 126].let { arrows[it] ?: it }
        140 -> "Del"
        else -> ""
    }

    /** The whole name, for the line that describes one key. */
    fun name(id: Int): String = when (id) {
        in 65..96 -> longer[id] ?: punctuation[id - 65]
        in 126..135 -> "${KeyCatalog.label(id)}, or ${off[id - 126]} without Num Lock"
        140 -> "Numpad ., or Delete without Num Lock"
        else -> KeyCatalog.label(id)
    }

    /** The key outside of its section, where "8" alone could be either of two keys. For labels and chords. */
    fun short(id: Int): String = when (id) {
        in 126..154 -> "KP ${legend(id)}"
        in 109..118, 159, 160, in 173..184 -> KeyCatalog.label(id)
        else -> legend(id)
    }

    private val modifiers = listOf(1 to "Ctrl", 2 to "Alt", 4 to "Shift", 8 to "Super")
    /** "Ctrl+Shift" */
    fun modifiers(mask: Int): String = modifiers.filter { mask and it.first != 0 }.joinToString("+") { it.second }
    /** "Ctrl+Shift+T" */
    fun chord(id: Int, mods: Int): String = if (mods and 15 == 0) short(id) else "${modifiers(mods)}+${short(id)}"
}
