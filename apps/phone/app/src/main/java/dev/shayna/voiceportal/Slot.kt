package dev.shayna.voiceportal

enum class KeyMode(val wire: Int) { TAP(0), PRESS(1), RELEASE(2) }

sealed interface BindingStep {
    data class Key(val key: Int, val mods: Int = 0, val mode: KeyMode = KeyMode.TAP) : BindingStep
    data class Text(val value: String) : BindingStep
    data class Action(val name: String) : BindingStep
    data class Preset(val name: String) : BindingStep
    data class Modifier(val mask: Int) : BindingStep
    data class Pointer(val button: Int, val mode: KeyMode = KeyMode.TAP) : BindingStep
    enum class Local(val label: String) : BindingStep {
        AUX("Open Aux"), PANEL("Open panel"), MENU("Open menu"), MUTE("Toggle mic mute"), TYPE("Open phone keyboard")
    }
    data object Keyboard : BindingStep
}

/** An ordered definition; preset steps are resolved live immediately before execution. */
data class Slot(val label: String, val steps: List<BindingStep> = emptyList())
