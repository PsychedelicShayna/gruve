package dev.shayna.voiceportal

/**
 * What a binding asks the phone itself to do. Nothing of this reaches the computer.
 *
 * Buttons saved by version 14 name parts of its screen that are gone. [of] maps them to the nearest
 * thing: its panel is the deck and its menu is the More face.
 */
enum class PhoneAction(val label: String, val step: BindingStep) {
    OPEN_KEYS("Open Keys", BindingStep.Local.KEYS),
    OPEN_VOICE("Open Voice", BindingStep.Local.VOICE),
    OPEN_MIC("Open Mic", BindingStep.Local.MIC),
    OPEN_MORE("Open More", BindingStep.Local.MORE),
    TOGGLE_KEYBOARD("Show or hide the phone keyboard", BindingStep.Keyboard),
    TOGGLE_MUTE("Mute or unmute the mic", BindingStep.Local.MUTE),
    TOGGLE_DECK("Fold or unfold the deck", BindingStep.Local.FOLD),
    /** Keys on the page named "Aux", or just Keys if there is no such page. */
    OPEN_AUX("Open Keys on Aux", BindingStep.Local.AUX),
    SHOW_KEYBOARD("Show the phone keyboard", BindingStep.Local.TYPE);

    companion object {
        /** The ones to offer for a new binding. The other two exist for old buttons. */
        val choices = entries - setOf(OPEN_AUX, SHOW_KEYBOARD)

        /** Null for a step that is not a phone action. */
        fun of(step: BindingStep): PhoneAction? = when (step) {
            BindingStep.Local.PANEL -> TOGGLE_DECK
            BindingStep.Local.MENU -> OPEN_MORE
            else -> entries.firstOrNull { it.step == step }
        }
    }
}
