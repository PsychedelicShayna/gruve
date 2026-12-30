package dev.shayna.voiceportal.ui

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.TextView

/** Text that appears and fades by itself. Touches go through it. */
@SuppressLint("ViewConstructor")
class Notice(context: Context, private val size: Float, color: Int) : TextView(context) {
    private val fade = Runnable { animate().alpha(0f).setDuration(200).withEndAction { visibility = INVISIBLE }.start() }

    init {
        setTextSize(TypedValue.COMPLEX_UNIT_SP, size)
        setTextColor(color)
        typeface = Theme.SANS
        gravity = Gravity.CENTER
        visibility = INVISIBLE
        accessibilityLiveRegion = ACCESSIBILITY_LIVE_REGION_POLITE
    }

    /** [forMs] null keeps it until the next one or [hide]. */
    fun show(message: String, forMs: Long?) {
        removeCallbacks(fade)
        animate().cancel()
        text = message
        visibility = VISIBLE; alpha = 1f
        if (forMs != null) postDelayed(fade, forMs)
    }

    fun hide() { removeCallbacks(fade); fade.run() }
}

/**
 * The main screen: status line, trackpad, deck, and the tabs or the edit bar. It gives every part its
 * place by [Arrangement] and paints what lies between and behind them.
 *
 * The deck decides its own height in portrait. While it is dragged it asks for a new layout with every
 * move, and the trackpad takes what is left.
 */
@SuppressLint("ViewConstructor")
class Shell(
    context: Context,
    private val status: View,
    private val pad: View,
    private val deck: View,
    private val rail: View,
    private val editBar: View,
) : ViewGroup(context) {
    enum class Bar { RAIL, EDIT, NONE }

    var bar = Bar.RAIL
        set(value) {
            field = value
            rail.visibility = if (value == Bar.RAIL) VISIBLE else GONE
            editBar.visibility = if (value == Bar.EDIT) VISIBLE else GONE
            requestLayout()
        }
    var landscape = false
        set(value) { if (field != value) { field = value; requestLayout() } }
    /** What Android's bars, the camera and the phone keyboard take. */
    var edges = Box(0, 0, 0, 0)
        set(value) { if (field != value) { field = value; requestLayout() } }

    /** At the top of the trackpad. */
    val hint = Notice(context, Theme.TEXT_SMALL, Theme.DIM)

    private val paint = Paint()
    private var places = Arrangement.of(0, 0, edges, Parts(0, 0, 0, 0), false, 0)

    init {
        setBackgroundColor(Theme.SHELL)
        clipChildren = false
        // Something other than the typing view has to be able to hold the focus.
        isFocusableInTouchMode = true
        descendantFocusability = FOCUS_BEFORE_DESCENDANTS
        defaultFocusHighlightEnabled = false
        listOf(status, pad, hint, deck, rail, editBar).forEach(::addView)
        bar = Bar.RAIL
    }

    private fun parts() = Parts(px(Theme.STATUS_HEIGHT), if (bar == Bar.NONE) 0 else px(Theme.RAIL_HEIGHT), px(Theme.COLUMN_WIDTH), px(SMALLEST_PAD))

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val width = MeasureSpec.getSize(widthMeasureSpec); val height = MeasureSpec.getSize(heightMeasureSpec)
        setMeasuredDimension(width, height)
        val parts = parts()
        val limit = Arrangement.deckLimit(height, edges, parts, landscape)
        val empty = Arrangement.of(width, height, edges, parts, landscape, 0)
        deck.measure(exactly(empty.deck.width), if (landscape) exactly(limit) else MeasureSpec.makeMeasureSpec(limit, MeasureSpec.AT_MOST))
        places = Arrangement.of(width, height, edges, parts, landscape, deck.measuredHeight)
        for ((view, box) in listOf(status to places.status, pad to places.pad, rail to places.bar, editBar to places.bar))
            if (view.visibility != GONE) view.measure(exactly(box.width), exactly(box.height))
        hint.measure(MeasureSpec.makeMeasureSpec((places.pad.width - 2 * px(Theme.STRIP_WIDTH)).coerceAtLeast(0), MeasureSpec.AT_MOST),
            MeasureSpec.makeMeasureSpec(places.pad.height, MeasureSpec.AT_MOST))
    }

    private fun exactly(size: Int) = MeasureSpec.makeMeasureSpec(size.coerceAtLeast(0), MeasureSpec.EXACTLY)

    override fun onLayout(changed: Boolean, l: Int, t: Int, r: Int, b: Int) {
        fun View.at(box: Box) = layout(box.left, box.top, box.right, box.bottom)
        status.at(places.status); pad.at(places.pad); deck.at(places.deck); rail.at(places.bar); editBar.at(places.bar)
        val x = places.pad.left + (places.pad.width - hint.measuredWidth) / 2
        hint.layout(x, places.pad.top + px(8f), x + hint.measuredWidth, places.pad.top + px(8f) + hint.measuredHeight)
        invalidate()
    }

    override fun dispatchDraw(canvas: Canvas) {
        fun fill(box: Box, color: Int) {
            paint.color = color
            canvas.drawRect(box.left.toFloat(), box.top.toFloat(), box.right.toFloat(), box.bottom.toFloat(), paint)
        }
        // The deck has round upper corners, and the trackpad shows behind them.
        if (!landscape) fill(places.deck.copy(bottom = minOf(places.deck.bottom, places.deck.top + px(Theme.RADIUS_DECK))), Theme.PAD)
        // The rail goes on behind Android's own bar.
        fill(Box(places.bar.left, places.bar.bottom, places.bar.right, height), Theme.PANEL)
        super.dispatchDraw(canvas)
    }

    private companion object { const val SMALLEST_PAD = 90f }
}
