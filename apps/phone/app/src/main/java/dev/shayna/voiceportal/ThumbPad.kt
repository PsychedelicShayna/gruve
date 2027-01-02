package dev.shayna.voiceportal

import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.DashPathEffect
import android.graphics.Paint
import android.graphics.RectF
import android.util.AttributeSet
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import kotlin.math.abs
import kotlin.math.hypot
import kotlin.math.min

/** Trackpad contacts belong to this view until their final lift, including overlaid zones. */
class ThumbPad @JvmOverloads constructor(context: Context, attrs: AttributeSet? = null) : View(context, attrs) {
    interface Listener {
        fun connected(): Boolean
        fun onDisconnectedTouch()
        fun onMove(dx: Float, dy: Float)
        /** Buttons 1–3: up=0, down=1, click=2; wheel 4–7: click=2. */
        fun onButton(button: Int, action: Int)
        fun onZoneTap(zone: Int)
        fun onZoneLongPress(zone: Int)
        fun onZonePress(zone: Int, pressed: Boolean)
        fun onPaneSwipe(next: Boolean)
    }

    companion object {
        const val LEFT_ZONES = 4
        const val CORNER = LEFT_ZONES
        const val ZONES = LEFT_ZONES + 1
        private const val CONTACTS = 32
        private const val TAP_MS = 300L
        private const val CHORD_MS = 150L
        private const val CLICK_MS = 180L
    }

    var listener: Listener? = null
    var labels: List<String> = List(ZONES) { "" }
        set(value) { field = value; invalidate() }
    var externalZoneViews = false
        set(value) { field = value; invalidate() }
    var drawZoneNotches = true
        set(value) { field = value; invalidate() }

    private val density = resources.displayMetrics.density
    private val slop = ViewConfiguration.get(context).scaledTouchSlop.toFloat()
    private val scrollStep = 18f * density
    private var zones = Array(ZONES) { RectF() }
    private val strip = RectF()
    private val border = RectF()
    private var suppliedZones = false
    private val originX = FloatArray(CONTACTS)
    private val originY = FloatArray(CONTACTS)
    private val tapX = FloatArray(CONTACTS)
    private val tapY = FloatArray(CONTACTS)
    private val lastX = FloatArray(CONTACTS)
    private val lastY = FloatArray(CONTACTS)
    private val drivers = IntArray(CONTACTS)
    private var driverCount = 0
    private enum class Mode { IDLE, UNDECIDED, POINTER, SCROLL, SELECT, PANE, ZONE, BLOCKED }
    private var mode = Mode.IDLE
    private var downAt = 0L
    private var chordAt = 0L
    private var peak = 0
    private var maxTapTravel = 0f
    private var committed = false
    private var inStrip = false
    private var zone = -1
    private var afterTap = false
    private var dragging = false
    private var pendingTap = false
    private var centerX = 0f
    private var centerY = 0f
    private var gestureX = 0f
    private var gestureY = 0f
    private var scrollX = 0f
    private var scrollY = 0f
    private var scrollAxis = 0 // 0 both, 1 horizontal, 2 vertical
    private var paneFired = false

    private val pendingClick = Runnable {
        pendingTap = false
        if (listener?.connected() == true) listener?.onButton(1, 2)
    }
    private val holdDrag = Runnable {
        if (mode == Mode.UNDECIDED && peak == 1 && afterTap && maxTapTravel <= slop && listener?.connected() == true) {
            dragging = true
            listener?.onButton(1, 1)
        }
    }
    private val outline = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE; strokeWidth = 1.5f * density; color = Color.argb(0x99, 0x8C, 0xCF, 0xA3)
        pathEffect = DashPathEffect(floatArrayOf(6 * density, 5 * density), 0f)
    }
    private val notch = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.rgb(0x8C, 0xCF, 0xA3); strokeWidth = 2f * density
    }
    private val fill = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.rgb(0x12, 0x18, 0x14) }
    private val text = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.rgb(0xE6, 0xE6, 0xE6); textSize = 14f * resources.displayMetrics.scaledDensity
        textAlign = Paint.Align.CENTER; typeface = android.graphics.Typeface.MONOSPACE
    }

    init {
        isClickable = true
        isNestedScrollingEnabled = false
        contentDescription = "Trackpad with edge button zones"
    }

    fun updateZoneBounds(zones: Array<RectF>, scrollStrip: RectF?) {
        if (mode == Mode.ZONE) { clearZone(); zone = -1; mode = Mode.BLOCKED }
        // Geometry changes happen on layout, never while classifying a gesture.
        if (this.zones.size != zones.size) this.zones = Array(zones.size) { RectF() }
        for (i in zones.indices) this.zones[i].set(zones[i])
        if (scrollStrip == null) strip.setEmpty() else strip.set(scrollStrip)
        suppliedZones = true
        invalidate()
    }

    private var inputEnabled = true

    /** Suspend before showing the editor, including any delayed tap or held drag. */
    fun setInputEnabled(enabled: Boolean) {
        if (inputEnabled == enabled) return
        inputEnabled = enabled
        removeCallbacks(pendingClick); removeCallbacks(holdDrag); pendingTap = false
        clearZone(); releaseDrag(); reset()
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        border.set(3 * density, 3 * density, w - 3 * density, h - 3 * density)
        if (!suppliedZones) {
            val gap = 6 * density
            val column = min(w * .2f, 76 * density)
            val row = (h - 6 * density - 5 * gap) / LEFT_ZONES
            for (i in 0 until LEFT_ZONES) {
                val top = 3 * density + gap + i * (row + gap)
                zones[i].set(3 * density + gap, top, 3 * density + gap + column, top + row)
            }
            zones[CORNER].set(w - column - 9 * density, 9 * density, w - 9 * density, min(row, h * .2f) + 9 * density)
        }
    }

    override fun onDraw(canvas: Canvas) {
        canvas.drawRoundRect(border, 14 * density, 14 * density, outline)
        for (i in zones.indices) {
            val z = zones[i]
            if (!externalZoneViews) {
                canvas.drawRoundRect(z, 10 * density, 10 * density, fill)
                canvas.drawText(labels.getOrElse(i) { "" }, z.centerX(), z.centerY() - (text.ascent() + text.descent()) / 2, text)
            }
            if (drawZoneNotches) {
                val x = if (i == CORNER) z.left else z.right
                canvas.drawLine(x - 5 * density, z.top, x + 5 * density, z.top, notch)
                canvas.drawLine(x - 5 * density, z.bottom, x + 5 * density, z.bottom, notch)
                if (i == CORNER) canvas.drawLine(x, z.top, x, z.top + 10 * density, notch)
            }
        }
        if (!strip.isEmpty) {
            canvas.drawLine(strip.left, strip.top, strip.left + 10 * density, strip.top, notch)
            canvas.drawLine(strip.left, strip.bottom, strip.left + 10 * density, strip.bottom, notch)
        }
    }

    private fun flushTap() {
        if (pendingTap) {
            removeCallbacks(pendingClick); pendingTap = false
            if (listener?.connected() == true) listener?.onButton(1, 2)
        }
    }

    private val editZone = Runnable {
        if (mode == Mode.ZONE && zone >= 0) {
            val index = zone
            clearZone()
            mode = Mode.BLOCKED
            listener?.onZoneLongPress(index)
        }
    }

    private fun clearZone() {
        removeCallbacks(editZone)
        if (zone >= 0) listener?.onZonePress(zone, false)
    }

    private fun recordTapTravel(event: MotionEvent) {
        for (i in 0 until event.pointerCount) {
            val id = event.getPointerId(i)
            maxTapTravel = maxOf(maxTapTravel, hypot(event.getX(i) - tapX[id], event.getY(i) - tapY[id]))
        }
    }

    private fun releaseDrag() {
        if (dragging) { listener?.onButton(1, 0); dragging = false }
    }

    private fun baseline(event: MotionEvent, excluding: Int = -1) {
        for (i in 0 until event.pointerCount) {
            if (i == excluding) continue
            val id = event.getPointerId(i)
            originX[id] = event.getX(i); originY[id] = event.getY(i)
            lastX[id] = originX[id]; lastY[id] = originY[id]
        }
        driverCount = 0
        mode = Mode.UNDECIDED
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (event.actionMasked == MotionEvent.ACTION_DOWN) {
            parent?.requestDisallowInterceptTouchEvent(true)
            stopNestedScroll()
        }
        if (!inputEnabled) return true
        val l = listener ?: return true
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                parent?.requestDisallowInterceptTouchEvent(true)
                downAt = event.eventTime; chordAt = downAt; peak = 1; maxTapTravel = 0f; committed = false
                scrollX = 0f; scrollY = 0f; paneFired = false; dragging = false
                baseline(event)
                val id = event.getPointerId(0)
                tapX[id] = event.x; tapY[id] = event.y
                zone = zones.indexOfLast { it.contains(event.x, event.y) }
                inStrip = strip.contains(event.x, event.y)
                if (inStrip) zone = -1
                if (zone >= 0) {
                    postDelayed(editZone, android.view.ViewConfiguration.getLongPressTimeout().toLong())
                    flushTap(); mode = Mode.ZONE; l.onZonePress(zone, true)
                    return true
                }
                if (!l.connected()) { mode = Mode.BLOCKED; l.onDisconnectedTouch(); return true }
                afterTap = pendingTap
                if (afterTap) { removeCallbacks(pendingClick); pendingTap = false; postDelayed(holdDrag, 300) }
            }
            MotionEvent.ACTION_POINTER_DOWN -> {
                if (mode == Mode.ZONE) { clearZone(); mode = Mode.BLOCKED }
                if (mode == Mode.BLOCKED) return true
                removeCallbacks(holdDrag)
                if (afterTap) { afterTap = false; l.onButton(1, 2) }
                if (mode == Mode.SELECT || dragging) { releaseDrag(); baseline(event) }
                peak = maxOf(peak, event.pointerCount); chordAt = event.eventTime
                val i = event.actionIndex; val id = event.getPointerId(i)
                tapX[id] = event.getX(i); tapY[id] = event.getY(i)
                // A new resting contact does not move the already-committed driver.
                if (mode == Mode.UNDECIDED) {
                    originX[id] = tapX[id]; originY[id] = tapY[id]
                    lastX[id] = tapX[id]; lastY[id] = tapY[id]
                }
                if (inStrip) { mode = Mode.BLOCKED; committed = true }
            }
            MotionEvent.ACTION_MOVE -> {
                if (mode == Mode.ZONE) {
                    val id = event.getPointerId(0)
                    if (hypot(event.x - tapX[id], event.y - tapY[id]) > slop) { clearZone(); mode = Mode.BLOCKED }
                    return true
                }
                if (mode == Mode.BLOCKED) return true
                if (!l.connected()) { releaseDrag(); mode = Mode.BLOCKED; return true }
                recordTapTravel(event)
                if (mode == Mode.UNDECIDED) classify(event, l)
                when (mode) {
                    Mode.POINTER -> {
                        val id = drivers[0]; val i = event.findPointerIndex(id)
                        if (i >= 0) {
                            if (afterTap && !dragging) { removeCallbacks(holdDrag); dragging = true; l.onButton(1, 1) }
                            val gain = originGain(event.getX(i) - originX[id], event.getY(i) - originY[id])
                            l.onMove((event.getX(i) - lastX[id]) * gain, (event.getY(i) - lastY[id]) * gain)
                        }
                    }
                    Mode.SCROLL, Mode.SELECT, Mode.PANE -> {
                        var x = 0f; var y = 0f; var n = 0
                        for (j in 0 until driverCount) {
                            val i = event.findPointerIndex(drivers[j])
                            if (i >= 0) { x += event.getX(i); y += event.getY(i); n++ }
                        }
                        if (n == driverCount && n > 0) {
                            x /= n; y /= n
                            val dx = x - centerX; val dy = y - centerY
                            when (mode) {
                                Mode.SCROLL -> scroll(if (scrollAxis == 2) 0f else dx, if (scrollAxis == 1) 0f else dy, l)
                                Mode.SELECT -> { val gain = originGain(x - gestureX, y - gestureY); l.onMove(dx * gain, dy * gain) }
                                Mode.PANE -> if (!paneFired && abs(x - gestureX) >= 64 * density && abs(x - gestureX) >= 2 * abs(y - gestureY)) {
                                    paneFired = true; l.onPaneSwipe(x < gestureX)
                                }
                                else -> {}
                            }
                            centerX = x; centerY = y
                        }
                    }
                    else -> {}
                }
                for (i in 0 until event.pointerCount) {
                    val id = event.getPointerId(i); lastX[id] = event.getX(i); lastY[id] = event.getY(i)
                }
            }
            MotionEvent.ACTION_POINTER_UP -> {
                if (mode == Mode.ZONE) { clearZone(); mode = Mode.BLOCKED }
                if (mode == Mode.BLOCKED) return true
                recordTapTravel(event)
                removeCallbacks(holdDrag)
                if (mode == Mode.SELECT || dragging) releaseDrag()
                baseline(event, event.actionIndex)
                afterTap = false
            }
            MotionEvent.ACTION_UP -> {
                recordTapTravel(event)
                removeCallbacks(holdDrag)
                when (mode) {
                    Mode.ZONE -> {
                        clearZone()
                        val id = event.getPointerId(0)
                        if (zone in zones.indices && event.eventTime - downAt <= 500 && hypot(event.x - tapX[id], event.y - tapY[id]) <= slop && zones[zone].contains(event.x, event.y)) l.onZoneTap(zone)
                    }
                    Mode.BLOCKED -> {}
                    else -> {
                        if (dragging) releaseDrag()
                        else if (!committed && maxTapTravel <= slop && event.eventTime - downAt <= TAP_MS && chordAt - downAt <= CHORD_MS) {
                            when (peak) {
                                1 -> if (afterTap) { l.onButton(1, 2); l.onButton(1, 2) } else { pendingTap = true; postDelayed(pendingClick, CLICK_MS) }
                                2 -> l.onButton(3, 2)
                                3 -> l.onButton(2, 2)
                            }
                        } else if (afterTap && !committed) l.onButton(1, 2)
                    }
                }
                performClick(); reset()
            }
            MotionEvent.ACTION_CANCEL -> {
                removeCallbacks(holdDrag); removeCallbacks(pendingClick); pendingTap = false
                clearZone(); releaseDrag(); reset()
            }
        }
        return true
    }

    private fun classify(e: MotionEvent, l: Listener) {
        driverCount = 0
        for (i in 0 until e.pointerCount) {
            val id = e.getPointerId(i)
            if (hypot(e.getX(i) - originX[id], e.getY(i) - originY[id]) > slop) drivers[driverCount++] = id
        }
        if (driverCount == 0) return
        if (driverCount == 1) {
            mode = if (inStrip) Mode.SCROLL else Mode.POINTER
            scrollAxis = 2
        } else {
            if (e.eventTime - downAt < CHORD_MS || driverCount > 4) return
            val threshold = (if (driverCount == 2) 12 else if (driverCount == 3) 16 else 24) * density
            val first = drivers[0]; val fi = e.findPointerIndex(first)
            val ax = e.getX(fi) - originX[first]; val ay = e.getY(fi) - originY[first]
            val am = hypot(ax, ay)
            val cosine = if (driverCount == 4) .8f else .7f
            for (j in 0 until driverCount) {
                val id = drivers[j]; val i = e.findPointerIndex(id)
                val bx = e.getX(i) - originX[id]; val by = e.getY(i) - originY[id]; val bm = hypot(bx, by)
                if (bm < threshold || (ax * bx + ay * by) < cosine * am * bm) return
            }
            mode = when (driverCount) { 2 -> Mode.SCROLL; 3 -> Mode.SELECT; else -> Mode.PANE }
            scrollAxis = if (abs(ax) >= 2 * abs(ay)) 1 else if (abs(ay) >= 2 * abs(ax)) 2 else 0
            if (mode == Mode.SELECT) { dragging = true; l.onButton(1, 1) }
        }
        committed = true
        centerX = 0f; centerY = 0f; gestureX = 0f; gestureY = 0f
        for (j in 0 until driverCount) {
            val id = drivers[j]
            centerX += lastX[id]; centerY += lastY[id]
            gestureX += originX[id]; gestureY += originY[id]
        }
        centerX /= driverCount; centerY /= driverCount
        gestureX /= driverCount; gestureY /= driverCount
    }

    private fun originGain(dx: Float, dy: Float): Float {
        val t = ((hypot(dx, dy) / density - 24) / 136).coerceIn(0f, 1f)
        return 1 + 1.5f * t * t * (3 - 2 * t)
    }

    private fun scroll(dx: Float, dy: Float, l: Listener) {
        scrollX += dx; scrollY += dy
        // The strip is a wheel: upward travel scrolls toward history. Two fingers stay natural.
        while (scrollY <= -scrollStep) { scrollY += scrollStep; l.onButton(if (inStrip) 4 else 5, 2) }
        while (scrollY >= scrollStep) { scrollY -= scrollStep; l.onButton(if (inStrip) 5 else 4, 2) }
        while (scrollX <= -scrollStep) { scrollX += scrollStep; l.onButton(7, 2) }
        while (scrollX >= scrollStep) { scrollX -= scrollStep; l.onButton(6, 2) }
    }

    override fun performClick(): Boolean { super.performClick(); return true }
    private fun reset() { mode = Mode.IDLE; zone = -1; afterTap = false; dragging = false; driverCount = 0 }
    override fun onDetachedFromWindow() {
        removeCallbacks(pendingClick); removeCallbacks(holdDrag); pendingTap = false
        clearZone(); releaseDrag(); reset()
        super.onDetachedFromWindow()
    }
}
