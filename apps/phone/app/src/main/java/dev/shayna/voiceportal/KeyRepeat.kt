package dev.shayna.voiceportal

/** Which keys repeat while a finger rests on them, and how fast. */
object KeyRepeat {
    const val DELAY_MS = 380L
    const val PERIOD_MS = 75L
    private const val SUPER = 8

    /**
     * Moving, deleting, typing and adjusting repeat. Enter, Escape, Home, End and the F-keys do not:
     * once is what is meant, and twice can do harm. The digits of the keypad count, because Num Lock
     * decides on the computer whether they are digits or arrows.
     */
    private val keys: Set<Int> = buildSet {
        addAll(1..36) // letters and digits
        addAll(51..56) // arrows, Page Up, Page Down
        addAll(58..61) // Delete, Backspace, Space, Tab
        addAll(65..96) // punctuation
        addAll(126..135) // keypad digits
        addAll(144..151) // keypad Home, End, arrows, Page Up, Page Down
        add(153) // keypad Delete
        addAll(listOf(156, 157, 168, 169)) // volume and brightness
    }

    /**
     * Whether holding this binding repeats it. [latched] are the modifiers it is pressed with. Only a
     * binding that taps one key does. A chord with Super is a command to the window manager.
     */
    fun repeats(slot: Slot, latched: Int = 0): Boolean {
        val key = slot.steps.singleOrNull() as? BindingStep.Key ?: return false
        return key.mode == KeyMode.TAP && key.key in keys && (key.mods or latched) and SUPER == 0
    }
}
