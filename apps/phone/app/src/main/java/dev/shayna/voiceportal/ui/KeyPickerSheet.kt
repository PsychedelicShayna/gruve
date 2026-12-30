// STUB: replaced by lane binding
package dev.shayna.voiceportal.ui

import dev.shayna.voiceportal.BindingStep

/** Every key of [dev.shayna.voiceportal.KeyCatalog] on a keyboard, for one key step with its modifiers. */
object KeyPickerSheet {
    /** [initial] is the key to begin with, if there is one. [onPick] is called for every key that is tried, and the sheet stays open until it is closed. */
    fun open(host: Host, title: String, initial: BindingStep.Key?, onPick: (BindingStep.Key) -> Unit) =
        host.openSheet(Sheet(title, words(host.context, "The key picker is not built yet.")))
}
