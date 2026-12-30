// STUB: replaced by lane binding
package dev.shayna.voiceportal.ui

/**
 * Edits the label and steps of one binding. Everything about the request is in [BindingRequest]. It
 * opens its levels with [Host.openSheet] and calls [BindingRequest.onResult] once, when the user is done.
 * [Host.library] has the presets, [Host.mic] the names of the host actions.
 */
object BindingSheet {
    fun open(host: Host, request: BindingRequest) =
        host.openSheet(Sheet(request.title, words(host.context, "The binding sheet is not built yet.")))
}
