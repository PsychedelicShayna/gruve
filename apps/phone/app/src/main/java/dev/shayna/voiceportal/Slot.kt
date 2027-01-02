package dev.shayna.voiceportal

enum class KeyMode(val wire: Int) { TAP(0), PRESS(1), RELEASE(2) }

sealed interface BindingStep {
    data class Key(val key: Int, val mods: Int = 0, val mode: KeyMode = KeyMode.TAP) : BindingStep
    data class Text(val value: String) : BindingStep
    data class Action(val name: String) : BindingStep
    data class Preset(val name: String) : BindingStep
    data class Modifier(val mask: Int) : BindingStep
    data class Pointer(val button: Int, val mode: KeyMode = KeyMode.TAP) : BindingStep
    /** Stored by name. Add values, never rename them: saved buttons of every version hold these. */
    enum class Local(val label: String) : BindingStep {
        AUX("Open Aux"), PANEL("Open panel"), MENU("Open menu"), MUTE("Toggle mic mute"), TYPE("Open phone keyboard"),
        KEYS("Open Keys"), VOICE("Open Voice"), MIC("Open Mic"), MORE("Open More"), FOLD("Fold or unfold the deck")
    }
    data object Keyboard : BindingStep
    /**
     * A step this version cannot read, usually saved by a newer one. It keeps its stored form, so
     * saving the layout again loses nothing, and a binding that holds one does not run at all.
     */
    data class Unknown(val json: String) : BindingStep
}

/** An ordered definition; preset steps are resolved live immediately before execution. */
data class Slot(val label: String, val steps: List<BindingStep> = emptyList())
