package dev.shayna.voiceportal.ui

import android.annotation.SuppressLint
import dev.shayna.voiceportal.BindingStep
import dev.shayna.voiceportal.KeyRepeat
import dev.shayna.voiceportal.ModifierLatch
import dev.shayna.voiceportal.Slot

/**
 * A key or tile of the deck that runs a binding: fires on touch-down, repeats if the binding does,
 * shows armed and locked modifiers, and opens edit mode when it is held and does not repeat.
 *
 * In edit mode a tap selects it and holding opens its binding sheet. Dragging is for the parent: it
 * can take the touch away in onInterceptTouchEvent.
 *
 * Call [show] in [Face.refresh] and [update] in [Face.onRemoteChanged].
 */
@SuppressLint("ViewConstructor")
open class SlotKey(private val host: Host, shape: Shape = Shape.KEY) : KeyButton(host.context, shape) {
    var slot: Slot? = null
        private set
    var place: Selection? = null
        private set
    private var note = ""
    private var plain = Look.NORMAL
    /** The modifiers that the touch-down went out with. It used the armed ones up, and they decide whether it repeats. */
    private var latched = 0
    /** What the touch-down made of the modifier that this key stands for. */
    private var switched = ModifierLatch.State.OFF

    init {
        onPress = {
            val slot = slot
            when {
                host.editing -> host.edit.selection = place
                slot != null -> {
                    latched = host.remote.modifiers
                    host.press(slot)
                    switched = state()
                }
            }
        }
        onRelease = { slot?.let(host::release) }
        onHold = ::held
    }

    /**
     * An empty place shows "+" in edit mode, and nothing at all otherwise. [sub] is the line under the
     * label, and [look] is how the key looks while no modifier changes it.
     */
    fun show(slot: Slot?, place: Selection, sub: String = "", look: Look = Look.NORMAL) {
        this.slot = slot; this.place = place; note = sub; plain = look
        visibility = if (slot == null && !host.editing) INVISIBLE else VISIBLE
        label = slot?.label?.ifEmpty { "·" } ?: "+"
        spoken = if (slot == null) "Empty place" else null
        macro = slot != null && slot.steps.size > 1
        isSelected = host.editing && host.edit.selection == place
        update()
    }

    /** Only what the modifiers change. */
    fun update() {
        val state = state()
        look = when (state) {
            ModifierLatch.State.OFF -> if (slot == null) Look.NORMAL else plain
            ModifierLatch.State.ARMED -> Look.ARMED
            ModifierLatch.State.LOCKED -> Look.LOCKED
        }
        sub = when (state) {
            ModifierLatch.State.OFF -> note
            ModifierLatch.State.ARMED -> "next key"
            ModifierLatch.State.LOCKED -> "locked"
        }
    }

    private fun mask() = (slot?.steps?.singleOrNull() as? BindingStep.Modifier)?.mask
    private fun state() = mask()?.let(host.remote::modifier) ?: ModifierLatch.State.OFF

    override fun canHold(): Boolean {
        if (host.editing) return true
        val slot = slot ?: return false
        // If another finger used the modifier meanwhile, it was held down as on a real keyboard.
        return !KeyRepeat.repeats(slot, latched) && state() == switched
    }

    private fun held() {
        val slot = slot; val place = place ?: return
        if (host.editing) return host.editBinding(place)
        // The touch-down of this hold switched the modifier. Holding is not meant to do that.
        if (slot != null && mask() != null) host.press(slot)
        host.startEditing(place)
    }
}
