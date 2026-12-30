// STUB: replaced by lane faces
package dev.shayna.voiceportal.ui

import dev.shayna.voiceportal.FaceId

/**
 * Computers, pointer, clipboard and About. Uses [Host.computers] to read, and [Host.changeComputer] for
 * every change of the active one. After a pointer setting changed it calls [Host.refresh].
 *
 * From the old Setup screen it also has to take over: the checks of every field, the phone ID
 * (savedPhoneId), and the note that changing the token here does not revoke the old pairing on the PC
 * (pairedPhoneId).
 */
class MoreFace(private val host: Host) : Face {
    override val id = FaceId.MORE
    override val title = "More"
    override val primary = KeyGrid(host.context, 2, Theme.TILE_HEIGHT).apply {
        addView(KeyButton(context, Shape.TILE).apply { label = "Send clipboard"; onPress = { host.sendClipboard() } })
        addView(KeyButton(context, Shape.TILE).apply { label = "Edit layout"; onPress = { host.startEditing() } })
    }
    override val more = KeyGrid(host.context, 2, Theme.TILE_HEIGHT).apply {
        addView(KeyButton(context, Shape.TILE).apply { label = "Pair a computer"; fireOnLift = true; onPress = { host.startPairing() } })
        addView(KeyButton(context, Shape.TILE).apply { label = "Enter details"; fireOnLift = true; onPress = { editComputer(host, null) } })
    }

    override fun refresh() {}

    companion object {
        /** Opens the form with the details of a saved computer, or an empty one if [name] is null. [PairIntro] opens it too. */
        fun editComputer(host: Host, name: String?) =
            host.openSheet(Sheet(name ?: "New computer", words(host.context, "The form for the details is not built yet.")))
    }
}
