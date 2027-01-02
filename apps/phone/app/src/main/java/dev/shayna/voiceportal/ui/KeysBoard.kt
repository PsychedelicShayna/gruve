package dev.shayna.voiceportal.ui

import android.annotation.SuppressLint
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.widget.FrameLayout
import dev.shayna.voiceportal.Slot
import kotlin.math.hypot

/**
 * A grid of keys: the bottom row of the Keys face, or one of its pages. A touch between two keys goes
 * to the nearer one.
 *
 * In edit mode a key can be dragged to another place, and the key that is there moves to where the
 * first one came from. That shows while the finger is down. [onMoved] is called once, when it lifts.
 */
@SuppressLint("ViewConstructor")
internal class KeysBoard(private val host: Host, private val onMoved: (from: Int, to: Int) -> Unit) : FrameLayout(host.context) {
    private val grid = KeyGrid(context, 4)
    private val slop = ViewConfiguration.get(context).scaledTouchSlop

    init {
        clipChildren = false
        addView(grid, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT))
    }

    /** Changes the keys that are there, because one of them may be under a finger. */
    fun show(columns: Int, slots: List<Slot?>, place: (Int) -> Selection) {
        if (dragging && (!host.editing || slots.size != grid.childCount || columns != grid.columns)) drop(-1)
        grid.columns = columns
        while (grid.childCount > slots.size) grid.removeViewAt(grid.childCount - 1)
        while (grid.childCount < slots.size) grid.addView(PlaceKey(host))
        slots.forEachIndexed { i, slot ->
            key(i).show(slot, place(i))
            // A "+" opens a sheet, which should not come up from brushing it. Paler, it is no plus key.
            key(i).fireOnLift = slot == null
            key(i).alpha = if (slot == null && !key(i).isSelected) .5f else 1f
        }
    }

    /**
     * The keys act when the finger comes down, so a page that has to be scrolled cannot be scrolled
     * without pressing one. Where there is little height, in landscape above all, they get lower instead.
     */
    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        // A ScrollView lets its content have any height, but still says how much there is. 0 means it did not.
        val room = MeasureSpec.getSize(heightMeasureSpec)
        val rows = (grid.childCount + grid.columns - 1) / grid.columns
        val fitting = if (room == 0 || rows == 0) Float.MAX_VALUE else ((room + px(Theme.GAP)) / rows - px(Theme.GAP)) / dp(1f)
        grid.rowHeight = fitting.coerceIn(LOWEST_KEY, Theme.KEY_HEIGHT)
        super.onMeasure(widthMeasureSpec, heightMeasureSpec)
    }

    fun update() { for (i in 0 until grid.childCount) key(i).update() }

    private fun key(index: Int) = grid.getChildAt(index) as SlotKey
    private fun keyAt(x: Float, y: Float) = cellAt(x, y, grid.width, px(grid.rowHeight), px(Theme.GAP), grid.columns, grid.childCount)

    // ------------------------------------------------- touches between keys

    private var nudgeX = 0f
    private var nudgeY = 0f

    override fun dispatchTouchEvent(event: MotionEvent): Boolean {
        if (event.actionMasked == MotionEvent.ACTION_DOWN && grid.childCount > 0) {
            val nearest = grid.getChildAt(keyAt(event.x, event.y))
            nudgeX = event.x.coerceIn(nearest.left + 1f, maxOf(nearest.left + 1f, nearest.right - 1f)) - event.x
            nudgeY = event.y.coerceIn(nearest.top + 1f, maxOf(nearest.top + 1f, nearest.bottom - 1f)) - event.y
        }
        event.offsetLocation(nudgeX, nudgeY)
        return try { super.dispatchTouchEvent(event) } finally { event.offsetLocation(-nudgeX, -nudgeY) }
    }

    // --------------------------------------------------------------- dragging

    private var dragging = false
    /** The place under the finger when it came down, or -1 if there is nothing to drag. */
    private var from = -1
    private var over = -1
    private var downX = 0f
    private var downY = 0f

    override fun onInterceptTouchEvent(event: MotionEvent): Boolean {
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                downX = event.x; downY = event.y
                // Whoever has just held a key to get into edit mode does not want to move it with the same touch.
                from = if (host.editing) keyAt(downX, downY).takeIf { it < grid.childCount && key(it).slot != null } ?: -1 else -1
                // A page that is higher than its room scrolls. A key that is dragged goes first.
                if (from >= 0) parent?.requestDisallowInterceptTouchEvent(true)
            }
            MotionEvent.ACTION_POINTER_DOWN -> from = -1
            MotionEvent.ACTION_MOVE -> if (from >= 0 && hypot(event.x - downX, event.y - downY) > slop) {
                // After this time the key has opened its binding sheet.
                if (!host.editing || event.eventTime - event.downTime >= Theme.HOLD_MS) from = -1 else lift()
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> from = -1
        }
        return dragging
    }

    @SuppressLint("ClickableViewAccessibility") // Not a control. The keys in it are.
    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (!dragging) return false
        when (event.actionMasked) {
            MotionEvent.ACTION_MOVE -> carry(event.x - downX, event.y - downY)
            MotionEvent.ACTION_POINTER_UP -> if (event.actionIndex == 0) drop(over)
            MotionEvent.ACTION_UP -> drop(over)
            MotionEvent.ACTION_CANCEL -> drop(-1)
        }
        return true
    }

    private fun lift() {
        dragging = true
        over = from
        key(from).run { animate().cancel(); translationZ = 1f }
    }

    private fun carry(dx: Float, dy: Float) {
        val key = key(from)
        key.translationX = dx.coerceIn(-key.left.toFloat(), (grid.width - key.right).toFloat())
        key.translationY = dy.coerceIn(-key.top.toFloat(), (grid.height - key.bottom).toFloat())
        val now = keyAt(key.x + key.width / 2f, key.y + key.height / 2f)
        if (now == over) return
        tick()
        if (over != from) glide(key(over), 0f, 0f)
        over = now
        if (over != from) key(over).let { glide(it, (key.left - it.left).toFloat(), (key.top - it.top).toFloat()) }
    }

    /** Ends the drag. With [to] at -1 the key goes back to where it was. */
    private fun drop(to: Int) {
        val dragged = key(from)
        val x = dragged.x; val y = dragged.y
        for (i in 0 until grid.childCount) grid.getChildAt(i).run { animate().cancel(); translationX = 0f; translationY = 0f; translationZ = 0f }
        val start = from
        dragging = false; from = -1; over = -1
        val end = if (to < 0) start else to
        // This puts the bindings into their new places at once. Only the way from the finger is left.
        if (end != start) onMoved(start, end)
        grid.getChildAt(end)?.let {
            it.translationX = x - it.left; it.translationY = y - it.top; it.translationZ = 1f
            glide(it, 0f, 0f)
        }
    }

    private fun glide(key: View, x: Float, y: Float) {
        key.animate().translationX(x).translationY(y).setDuration(MOVE_MS)
            .withEndAction { if (!dragging) key.translationZ = 0f }.start()
    }

    private companion object {
        const val MOVE_MS = 130L
        const val LOWEST_KEY = 34f
    }
}

/** A place of the deck. If it is empty, a tap on its "+" goes straight to the binding sheet. */
@SuppressLint("ViewConstructor")
private class PlaceKey(host: Host) : SlotKey(host) {
    init {
        val press = onPress
        onPress = {
            press?.invoke()
            if (host.editing && slot == null) place?.let(host::editBinding)
        }
    }
}
