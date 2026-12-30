// STUB: replaced by lane faces
package dev.shayna.voiceportal.ui

import dev.shayna.voiceportal.FaceId

/**
 * GRUVE's remote control: the tiles and phrases of [EditSession.voice], and one tile for every name in
 * [dev.shayna.voiceportal.MicSnapshot.hostActions]. The PC is asked for those while this face is visible.
 */
class VoiceFace(private val host: Host) : Face {
    override val id = FaceId.VOICE
    override val title get() = "Voice · ${host.computers.current}"
    override val primary = KeyGrid(host.context, 2, Theme.TILE_HEIGHT)
    override val more = words(host.context, "The Voice face is not built yet.")

    override fun refresh() {
        val slots = host.edit.voice.primary
        while (primary.childCount > slots.size) primary.removeViewAt(primary.childCount - 1)
        while (primary.childCount < slots.size) primary.addView(SlotKey(host, Shape.TILE))
        slots.forEachIndexed { i, slot -> (primary.getChildAt(i) as SlotKey).show(slot, Selection.Voice(VoiceGroup.PRIMARY, i)) }
    }
}
