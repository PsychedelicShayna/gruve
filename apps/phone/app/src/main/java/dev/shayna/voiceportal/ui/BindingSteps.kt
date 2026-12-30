package dev.shayna.voiceportal.ui

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Rect
import android.view.MotionEvent
import android.view.ViewConfiguration
import android.widget.LinearLayout
import kotlin.math.abs
import kotlin.math.roundToInt

/** Where a dragged step goes. All rows have the same height, so the distance decides alone. */
internal object BindingOrder {
    /** [offset] is how far the row was dragged and [pitch] the distance from one row to the next. */
    fun target(from: Int, offset: Float, pitch: Float, count: Int): Int =
        (from + offset / pitch).roundToInt().coerceIn(0, count - 1)

    /** How many places the row at [index] makes way while the one from [from] is over [to]: -1, 0 or 1. */
    fun shift(index: Int, from: Int, to: Int): Int = when (index) {
        in (from + 1)..to -> -1
        in to until from -> 1
        else -> 0
    }
}

/**
 * The steps of a binding in their order. A tap on a step edits it. With more than one, each has a
 * handle on the left: dragging it moves the step, and a tap moves it one place up, for whoever cannot
 * or does not want to drag.
 */
@SuppressLint("ViewConstructor")
internal class BindingSteps(
    context: Context,
    private val onEdit: (Int) -> Unit,
    private val onRemove: (Int) -> Unit,
    private val onMove: (Int, Int) -> Unit,
) : LinearLayout(context) {
    class Row(val title: String, val kind: String, val problem: String?)

    private val pitch get() = px(ROW) + px(Theme.GAP)
    private val rows get() = (0 until childCount).map(::getChildAt)

    init { orientation = VERTICAL; clipChildren = false; clipToPadding = false }

    fun show(steps: List<Row>) {
        removeAllViews()
        steps.forEachIndexed { index, step ->
            val number = if (steps.size > 1) "${index + 1}. " else ""
            addView(LinearLayout(context).apply {
                clipChildren = false
                if (steps.size > 1) addView(Handle(index, step.title), LayoutParams(px(Theme.TOUCH), LayoutParams.MATCH_PARENT).apply { rightMargin = px(Theme.GAP) })
                addView(KeyButton(context, Shape.TILE).apply {
                    label = number + step.title
                    sub = step.problem ?: step.kind
                    if (step.problem != null) look = Look.DANGER
                    fireOnLift = true
                    onPress = { onEdit(index) }
                }, LayoutParams(0, LayoutParams.MATCH_PARENT, 1f))
                addView(KeyButton(context).apply {
                    label = "×"; textSize = 20f
                    spoken = "Remove step ${step.title}"
                    fireOnLift = true
                    onPress = { onRemove(index) }
                }, LayoutParams(px(Theme.TOUCH), LayoutParams.MATCH_PARENT).apply { leftMargin = px(Theme.GAP) })
            }, LayoutParams(LayoutParams.MATCH_PARENT, px(ROW)).apply { if (index > 0) topMargin = px(Theme.GAP) })
        }
    }

    /** While a finger holds it, the rows only look moved. The order changes once, on the lift. */
    @SuppressLint("ClickableViewAccessibility", "ViewConstructor")
    private inner class Handle(private val index: Int, title: String) : KeyButton(context) {
        private val slop = ViewConfiguration.get(context).scaledTouchSlop
        private val place = IntArray(2)
        /** From the upper edge of the row to the finger. */
        private var grip = 0f
        private var downY = 0f
        private var dragging = false
        private var to = index

        init {
            label = "≡"; textSize = 18f
            spoken = "Move step $title up"
            fireOnLift = true
            // The first one goes to the end.
            onPress = { onMove(index, if (index == 0) rows.lastIndex else index - 1) }
        }

        private fun fingerInList(event: MotionEvent): Float {
            this@BindingSteps.getLocationOnScreen(place)
            return event.rawY - place[1]
        }

        override fun onTouchEvent(event: MotionEvent): Boolean {
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    // The list must not scroll away with the row.
                    parent?.requestDisallowInterceptTouchEvent(true)
                    downY = event.rawY; grip = fingerInList(event) - index * pitch
                    dragging = false; to = index
                }
                MotionEvent.ACTION_MOVE -> {
                    if (!dragging && abs(event.rawY - downY) > slop) begin(event)
                    if (dragging) drag(event)
                }
                MotionEvent.ACTION_UP -> if (dragging) {
                    val target = to
                    end()
                    if (target != index) onMove(index, target)
                    return true
                }
                MotionEvent.ACTION_CANCEL -> if (dragging) { end(); return true }
            }
            return if (dragging) true else super.onTouchEvent(event)
        }

        private fun begin(event: MotionEvent) {
            dragging = true
            // It is not a tap any more.
            MotionEvent.obtain(event).let { it.action = MotionEvent.ACTION_CANCEL; super.onTouchEvent(it); it.recycle() }
            isPressed = true
            thump()
            rows[index].translationZ = 1f
        }

        private fun drag(event: MotionEvent) {
            val row = rows[index]
            val last = (rows.size - 1) * pitch
            val top = (fingerInList(event) - grip).coerceIn(0f, last.toFloat())
            row.translationY = top - index * pitch
            val next = BindingOrder.target(index, row.translationY, pitch.toFloat(), rows.size)
            if (next != to) {
                to = next
                tick()
                rows.forEachIndexed { i, other ->
                    if (i != index) other.animate().translationY((BindingOrder.shift(i, index, to) * pitch).toFloat()).setDuration(MAKE_WAY_MS).start()
                }
            }
            // Near the edge of a long list this scrolls. The row itself would be looked for where it was before.
            this@BindingSteps.requestRectangleOnScreen(Rect(0, top.toInt(), row.width, top.toInt() + row.height), true)
        }

        private fun end() {
            dragging = false
            isPressed = false
            for (row in rows) { row.animate().cancel(); row.translationY = 0f; row.translationZ = 0f }
        }
    }

    private companion object {
        const val ROW = 54f
        const val MAKE_WAY_MS = 90L
    }
}
