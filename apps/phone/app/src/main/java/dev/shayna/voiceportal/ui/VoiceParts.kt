package dev.shayna.voiceportal.ui

import dev.shayna.voiceportal.BindingStep
import dev.shayna.voiceportal.KeyCatalog
import dev.shayna.voiceportal.KeyMode
import dev.shayna.voiceportal.PhoneAction
import dev.shayna.voiceportal.Slot

// What the Voice face works out without views, so that protocol-test can check it.

/** What a tile sends, in the few words that fit under its name. */
internal fun voiceTileNote(slot: Slot): String {
    val step = slot.steps.singleOrNull()
        ?: return if (slot.steps.isEmpty()) "not bound yet" else "${slot.steps.size} steps"
    return when (step) {
        is BindingStep.Key -> when (step.mode) {
            KeyMode.TAP -> ""
            KeyMode.PRESS -> "holds "
            KeyMode.RELEASE -> "lets go of "
        } + KeyCatalog.chordLabel(step.key, step.mods)
        is BindingStep.Text -> "types “${step.value.replace('\n', ' ')}”"
        is BindingStep.Action -> "runs ${step.name}"
        is BindingStep.Preset -> step.name
        is BindingStep.Pointer -> when (step.button) { 1 -> "left click"; 2 -> "middle click"; 3 -> "right click"; else -> "wheel" }
        is BindingStep.Modifier -> "for the next key"
        is BindingStep.Unknown -> "from a newer version"
        else -> PhoneAction.of(step)?.label.orEmpty()
    }
}

/** Where a tile of the bottom row lies. */
internal data class VoiceCell(val left: Int, val right: Int) { val width get() = right - left }

/**
 * The bottom row: the first tile is as wide as two others and stands [apart] from them, so that a
 * thumb that is after one of the others does not end a dictation. [adds] is the width of a last tile
 * for adding one, or 0 if there is none.
 */
internal fun voiceRow(width: Int, tiles: Int, gap: Int, apart: Int, adds: Int): List<VoiceCell> {
    val adding = if (adds > 0) 1 else 0
    val count = tiles + adding
    if (count == 0) return emptyList()
    val gaps = if (count == 1) 0 else apart + (count - 2) * gap
    val room = (width - gaps - adds).coerceAtLeast(0)
    val shares = tiles + 1
    var used = 0
    var x = 0
    return List(count) { i ->
        val size = if (i == tiles) adds else {
            // Rounded from the whole, so that the last tile ends exactly at the edge.
            val before = room * used / shares
            used += if (i == 0) 2 else 1
            room * used / shares - before
        }
        VoiceCell(x, x + size).also { x += size + if (i == 0) apart else gap }
    }
}
