package dev.shayna.voiceportal.ui

import dev.shayna.voiceportal.BindingStep
import dev.shayna.voiceportal.KeyCatalog
import dev.shayna.voiceportal.KeyMode
import dev.shayna.voiceportal.KeyRows
import dev.shayna.voiceportal.PhoneAction
import dev.shayna.voiceportal.PortalProtocol
import dev.shayna.voiceportal.SlotCodec

/** The kinds of steps that can be added. An unknown step has none: it can only be kept or removed. */
internal enum class BindingKind(val label: String) {
    KEY("Key"), TEXT("Text"), ACTION("Host action"), PRESET("Preset"), PHONE("Phone action"), POINTER("Pointer"), MODIFIER("Modifier");

    companion object {
        fun of(step: BindingStep): BindingKind? = when (step) {
            is BindingStep.Key -> KEY
            is BindingStep.Text -> TEXT
            is BindingStep.Action -> ACTION
            is BindingStep.Preset -> PRESET
            is BindingStep.Local, BindingStep.Keyboard -> PHONE
            is BindingStep.Pointer -> POINTER
            is BindingStep.Modifier -> MODIFIER
            is BindingStep.Unknown -> null
        }
    }
}

/** How steps are called on the screen. No views and no state. */
internal object BindingWords {
    private const val LABEL_LENGTH = 14
    private val buttons = listOf("Left", "Middle", "Right")
    private fun button(step: BindingStep.Pointer) = buttons.getOrElse(step.button - 1) { "Unknown" }

    fun preset(name: String): String = when (name) {
        "tmux.prefix" -> "tmux prefix"
        "tmux.nextPane" -> "Next tmux pane"
        "tmux.previousPane" -> "Previous tmux pane"
        else -> name
    }

    fun title(step: BindingStep): String = when (step) {
        is BindingStep.Key -> KeyRows.chord(step.key, step.mods)
        is BindingStep.Text -> if (step.value.isEmpty()) "No text" else "“${step.value.replace("\n", " ⏎ ")}”"
        is BindingStep.Action -> step.name.ifEmpty { "No name" }
        is BindingStep.Preset -> preset(step.name)
        is BindingStep.Modifier -> KeyRows.modifiers(step.mask).ifEmpty { "No modifier" }
        is BindingStep.Pointer -> when (step.mode) {
            KeyMode.TAP -> "${button(step)} click"
            KeyMode.PRESS -> "Press the ${button(step).lowercase()} button"
            KeyMode.RELEASE -> "Let go of the ${button(step).lowercase()} button"
        }
        is BindingStep.Local, BindingStep.Keyboard -> PhoneAction.of(step)?.label.orEmpty()
        is BindingStep.Unknown -> "Unknown step"
    }

    /** The line under [title]. */
    fun kind(step: BindingStep): String = when (step) {
        is BindingStep.Key -> when (step.mode) {
            KeyMode.TAP -> "Key"
            KeyMode.PRESS -> "Key, pressed and kept down"
            KeyMode.RELEASE -> "Key, let go"
        }
        is BindingStep.Text -> "Text"
        is BindingStep.Action -> "Host action"
        is BindingStep.Preset -> "Preset"
        is BindingStep.Modifier -> "Modifier for the next key"
        is BindingStep.Pointer -> "Pointer"
        is BindingStep.Local, BindingStep.Keyboard -> "On this phone"
        is BindingStep.Unknown -> "From a newer version. The button does nothing."
    }

    /** Several steps in one line, for the list of presets. */
    fun summary(steps: List<BindingStep>): String = steps.joinToString(", ", transform = ::title).ifEmpty { "Nothing" }

    /** What to write on a button that begins with this step. */
    fun label(step: BindingStep): String = when (step) {
        is BindingStep.Text -> step.value.trim().lineSequence().first().let { if (it.length <= LABEL_LENGTH) it else it.take(LABEL_LENGTH - 1).trimEnd() + "…" }
        is BindingStep.Preset -> when (step.name) {
            "tmux.prefix" -> "Prefix"
            "tmux.nextPane" -> "Pane ›"
            "tmux.previousPane" -> "‹ Pane"
            else -> step.name
        }
        is BindingStep.Pointer -> if (step.mode == KeyMode.TAP) title(step) else button(step)
        is BindingStep.Local, BindingStep.Keyboard -> when (PhoneAction.of(step)) {
            PhoneAction.OPEN_KEYS -> "Keys"
            PhoneAction.OPEN_VOICE -> "Voice"
            PhoneAction.OPEN_MIC -> "Mic"
            PhoneAction.OPEN_MORE -> "More"
            PhoneAction.TOGGLE_KEYBOARD, PhoneAction.SHOW_KEYBOARD -> "Type"
            PhoneAction.TOGGLE_MUTE -> "Mute"
            PhoneAction.TOGGLE_DECK -> "Deck"
            PhoneAction.OPEN_AUX -> "Aux"
            null -> ""
        }
        is BindingStep.Unknown -> ""
        else -> title(step)
    }

    /**
     * Whether [text] only names what the step does, in one of the ways that this app or an older
     * version writes it. Such a label should change with the step. Any other one is the user's own.
     */
    fun names(text: String, step: BindingStep): Boolean {
        val names = when (step) {
            is BindingStep.Key -> {
                val keys = KeyCatalog.keys.getOrNull(step.key - 1)?.let { listOf(KeyRows.legend(it.id), KeyRows.short(it.id), KeyRows.small(it.id), it.label, it.keysym) }.orEmpty()
                if (step.mods == 0) keys else {
                    val terse = listOf(1 to "C-", 2 to "M-", 4 to "S-", 8 to "s-").filter { step.mods and it.first != 0 }.joinToString("") { it.second }
                    keys.flatMap { listOf("${KeyRows.modifiers(step.mods)}+$it", terse + it) }
                }
            }
            is BindingStep.Pointer -> listOf(title(step), button(step))
            is BindingStep.Local -> listOf(title(step), step.label)
            else -> listOf(title(step))
        } + label(step)
        return names.any { it.isNotEmpty() && it.equals(text.trim(), ignoreCase = true) }
    }

    /** What is wrong with a step, short enough for one line. Null if it can run. Presets are the business of [BindingDraft]. */
    fun problem(step: BindingStep): String? {
        try {
            SlotCodec.validate(step)
            if (step is BindingStep.Text) { if (step.value.isEmpty()) return "There is no text yet"; PortalProtocol.text(step.value) }
            return null
        } catch (_: IllegalArgumentException) {
            return when (step) {
                is BindingStep.Key -> "This key does not exist"
                is BindingStep.Text -> "This text is too long or has characters that cannot be sent"
                is BindingStep.Action -> when {
                    step.name.isEmpty() -> "There is no name yet"
                    step.name.length > PortalProtocol.MAX_ACTION_NAME -> "At most ${PortalProtocol.MAX_ACTION_NAME} characters"
                    else -> "Only letters, digits, - and _"
                }
                is BindingStep.Preset -> "Choose a preset"
                is BindingStep.Modifier -> "Choose at least one modifier"
                is BindingStep.Pointer -> "Choose a pointer button"
                else -> "This step cannot be used"
            }
        }
    }
}
