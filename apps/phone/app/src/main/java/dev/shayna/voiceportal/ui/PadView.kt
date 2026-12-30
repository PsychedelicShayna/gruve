// STUB: replaced by lane pad
package dev.shayna.voiceportal.ui

import android.annotation.SuppressLint
import android.graphics.Canvas
import android.view.MotionEvent
import android.view.View
import kotlin.math.hypot

/**
 * The trackpad: the pointer, the edge strip and the floating buttons, and in edit mode their editor.
 *
 * To the computer: [Host.remote] for move, scroll, click, down and up, with [Host.commitTyping] before
 * a pointer button. [Host.fire] for the binding of a button, and for a four-finger swipe
 * ([dev.shayna.voiceportal.Deck.previousPane] and nextPane in [EditSession.deck]).
 *
 * Editing: [Host.startEditing] with [Selection.Pad] when a button is held, and [Host.editBinding] when
 * it is held in edit mode. [EditSession.changePad] once per finished gesture. A tap on nothing clears
 * [EditSession.selection], or calls [Host.stopEditing] if nothing was selected.
 *
 * Settings: tap mode, scroll direction and strip side are in [Host.ui]. Read them when a finger comes
 * down. The buttons are drawn by [KeyPainter] with [Shape.PAD].
 *
 * It also has to keep Android's back gesture away from the edge strip with systemGestureExclusionRects.
 * Android grants at most 200 dp of an edge, so take the lower end, where the thumb is.
 */
@SuppressLint("ViewConstructor", "ClickableViewAccessibility")
class PadView(private val host: Host) : View(host.context) {
    /** The buttons, the selection, a pointer setting or edit mode changed. */
    fun refresh() = invalidate()

    /** The link or the modifiers changed. Buttons that are modifiers show whether they are armed. */
    fun onRemoteChanged() = invalidate()

    /** Forget the gesture that is going on, let go of what it holds, and do nothing until all fingers are up. Called when edit mode starts or ends, a sheet opens, the phone turns or the app goes away. */
    fun settle() { down = null; moved = true }

    private val painter = KeyPainter(context)
    private var down: MotionEvent.PointerCoords? = null
    private var moved = false
    private var lastX = 0f
    private var lastY = 0f

    init { setBackgroundColor(Theme.PAD) }

    override fun onDraw(canvas: Canvas) {
        for (button in host.edit.pad) painter.draw(canvas, button.bounds(width, height), button.slot.label, shape = Shape.PAD,
            selected = host.edit.selection == Selection.Pad(button.id), macro = button.slot.steps.size > 1)
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                down = MotionEvent.PointerCoords().also { event.getPointerCoords(0, it) }
                moved = false; lastX = event.x; lastY = event.y
            }
            MotionEvent.ACTION_MOVE -> down?.let {
                if (hypot(event.x - it.x, event.y - it.y) > dp(12f)) moved = true
                if (moved) host.remote.move(event.x - lastX, event.y - lastY)
                lastX = event.x; lastY = event.y
            }
            MotionEvent.ACTION_UP -> if (down != null && !moved) tap(event.x, event.y)
        }
        return true
    }

    private fun tap(x: Float, y: Float) {
        val button = host.edit.pad.lastOrNull { it.bounds(width, height).contains(x, y) }
        when {
            host.editing && button == null && host.edit.selection == null -> host.stopEditing()
            host.editing -> host.edit.selection = button?.let { Selection.Pad(it.id) }
            button != null -> host.fire(button.slot)
            !host.remote.linked -> host.remote.explainNotLinked()
            else -> { host.commitTyping(); host.remote.click(1) }
        }
    }
}
