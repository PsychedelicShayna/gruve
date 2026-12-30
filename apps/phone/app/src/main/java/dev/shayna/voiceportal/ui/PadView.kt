package dev.shayna.voiceportal.ui

import android.annotation.SuppressLint
import android.graphics.Canvas
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.Path
import android.graphics.Rect
import android.graphics.RectF
import android.graphics.Shader
import android.os.Build
import android.os.SystemClock
import android.view.MotionEvent
import android.view.View
import dev.shayna.voiceportal.BindingStep
import dev.shayna.voiceportal.ModifierLatch
import dev.shayna.voiceportal.PadButton
import dev.shayna.voiceportal.Slot
import dev.shayna.voiceportal.StripSide

/**
 * The trackpad: the pointer, the strip at the edge that scrolls, and the floating buttons. In edit
 * mode the same fingers arrange the buttons.
 *
 * [PadGestures] and [PadEditor] decide what the fingers mean. This view feeds them, draws, and passes
 * on what they say: to the computer through [Host], and to the layout through [EditSession], once per
 * finished gesture. It is one view with everything in it, because a touch on a button can still turn
 * into movement of the pointer.
 */
@SuppressLint("ViewConstructor", "ClickableViewAccessibility")
class PadView(private val host: Host) : View(host.context) {
    private val density = resources.displayMetrics.density
    private val gestures = PadGestures(density, Theme.HOLD_MS)
    private val editor = PadEditor(density, Theme.HOLD_MS)
    /** The buttons of the pad that have a finger on them. */
    private val pressed = HashSet<Long>()

    init {
        setBackgroundColor(Theme.PAD)
        // For a screen reader, which clicks a view as a whole. The focus belongs to the typing view.
        isClickable = true
        isFocusable = false
        describe()
    }

    /** The buttons, the selection, a pointer setting or edit mode changed. */
    fun refresh() { describe(); keepBackAway(); invalidate() }

    /** The link or the modifiers changed. Buttons that are modifiers show whether they are armed. */
    fun onRemoteChanged() = invalidate()

    /** Forget the gesture that is going on, let go of what it holds, and do nothing until all fingers are up. Called when edit mode starts or ends, a sheet opens, the phone turns or the app goes away. */
    fun settle() {
        editor.cancel()
        perform(gestures.cancel())
        schedule()
        invalidate()
    }

    override fun onDetachedFromWindow() { settle(); super.onDetachedFromWindow() }

    // ---------------------------------------------------------------- touch

    override fun onTouchEvent(event: MotionEvent): Boolean {
        val strip = gestures.onStrip
        if (event.actionMasked == MotionEvent.ACTION_CANCEL) settle()
        else if (host.editing) edit(event) else gesture(event)
        if (strip != gestures.onStrip) invalidate()
        schedule()
        return true
    }

    private fun MotionEvent.touch(i: Int) = PadTouch(getPointerId(i), getX(i), getY(i))

    private fun gesture(event: MotionEvent) {
        gestures.linked = host.remote.linked
        val touch = event.touch(event.actionIndex)
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN -> {
                val first = event.actionMasked == MotionEvent.ACTION_DOWN
                if (first) { gestures.tapMode = host.ui.tapMode; gestures.natural = host.ui.naturalScroll }
                perform(gestures.down(touch, target(touch.x, touch.y), event.eventTime, first))
            }
            MotionEvent.ACTION_MOVE -> {
                // Android collects several positions into one event. The speed of the finger is in all of them.
                for (h in 0 until event.historySize) perform(gestures.move(List(event.pointerCount) {
                    PadTouch(event.getPointerId(it), event.getHistoricalX(it, h), event.getHistoricalY(it, h))
                }, event.getHistoricalEventTime(h)))
                perform(gestures.move(List(event.pointerCount) { event.touch(it) }, event.eventTime))
            }
            MotionEvent.ACTION_POINTER_UP, MotionEvent.ACTION_UP -> perform(gestures.up(touch, event.eventTime))
        }
    }

    private fun edit(event: MotionEvent) {
        val time = event.eventTime
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> arrange(editor.down(event.touch(0), time, host.edit.pad.map { it.box() },
                (host.edit.selection as? Selection.Pad)?.id, width, height))
            MotionEvent.ACTION_MOVE -> for (i in 0 until event.pointerCount) arrange(editor.move(event.touch(i), time))
            MotionEvent.ACTION_POINTER_UP, MotionEvent.ACTION_UP -> arrange(editor.up(event.touch(event.actionIndex), time))
        }
        invalidate()
    }

    private var waitingFor: Long? = null

    /** Runs when a finger has rested long enough to mean something. */
    private val rest = Runnable {
        waitingFor = null
        val now = SystemClock.uptimeMillis()
        gestures.linked = host.remote.linked
        perform(gestures.tick(now))
        arrange(editor.tick(now))
        schedule()
    }

    private fun schedule() {
        val next = listOfNotNull(gestures.deadline, editor.deadline).minOrNull()
        if (next == waitingFor) return
        waitingFor = next
        removeCallbacks(rest)
        if (next != null) postDelayed(rest, (next - SystemClock.uptimeMillis()).coerceAtLeast(0))
    }

    /**
     * A button wins over the strip where the two overlap. Whoever put a button at the edge meant the
     * whole button, as in version 14; the strip keeps the rest of the edge.
     */
    private fun target(x: Float, y: Float): PadTarget {
        host.edit.pad.lastOrNull { it.bounds(width, height).contains(x, y) }?.let { return PadTarget.Button(it.id) }
        return if (strip()?.contains(x, y) == true) PadTarget.Strip else PadTarget.Surface
    }

    // -------------------------------------------------------- what it leads to

    private fun perform(events: List<PadEvent>) = events.forEach(::perform)

    private fun perform(event: PadEvent) {
        val remote = host.remote
        when (event) {
            is PadEvent.Move -> remote.move(event.dx, event.dy)
            is PadEvent.Scroll -> remote.scroll(event.button)
            is PadEvent.Click -> { host.commitTyping(); remote.click(event.button) }
            is PadEvent.Down -> { host.commitTyping(); remote.down(event.button) }
            is PadEvent.Up -> remote.up(event.button)
            PadEvent.Grabbed -> { thump(); host.hint("Holding. Drag, then lift to drop.", keep = true) }
            PadEvent.Dropped -> host.hint("Dropped")
            is PadEvent.Press -> { pressed += event.id; invalidate() }
            is PadEvent.Release -> { pressed -= event.id; invalidate() }
            is PadEvent.Fire -> host.edit.slot(Selection.Pad(event.id))?.let { tick(); host.fire(it) }
            is PadEvent.Hold -> { thump(); host.startEditing(Selection.Pad(event.id)) }
            is PadEvent.Pane -> { tick(); host.fire(host.edit.deck.run { if (event.next) nextPane else previousPane }) }
            PadEvent.NotLinked -> remote.explainNotLinked()
        }
    }

    private fun arrange(events: List<PadEdit>) = events.forEach(::arrange)

    private fun arrange(event: PadEdit) {
        val edit = host.edit
        when (event) {
            is PadEdit.Select -> edit.selection = Selection.Pad(event.id)
            is PadEdit.Place -> event.box.let { box ->
                edit.changePad(edit.pad.map { if (it.id == box.id) it.copy(x = box.x, y = box.y, width = box.width, height = box.height) else it })
            }
            is PadEdit.Bind -> { thump(); host.editBinding(Selection.Pad(event.id)) }
            is PadEdit.Create -> {
                thump()
                val id = edit.newPadId()
                edit.changePad(edit.pad + event.box.run { PadButton(id, x, y, width, height, Slot("")) })
                edit.selection = Selection.Pad(id)
                host.hint("New button. Hold it to choose what it does.", keep = true)
            }
            PadEdit.Void -> if (edit.selection != null) edit.selection = null else host.stopEditing()
        }
    }

    private fun PadButton.box() = PadBox(id, x, y, width, height)

    /** Comes only from screen readers and switches. Touch is handled above. */
    override fun performClick(): Boolean {
        super.performClick()
        if (!host.editing) perform(if (host.remote.linked) PadEvent.Click(1) else PadEvent.NotLinked)
        return true
    }

    private fun describe() {
        val names = host.edit.pad.joinToString { it.slot.label.ifEmpty { "without a name" } }
        contentDescription = if (host.editing) "Trackpad, arranging. Tap a button to select it, drag to move it, hold to choose what it does. Buttons: $names"
            else "Trackpad. Buttons: $names"
    }

    // ------------------------------------------------------- Android's gestures

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        dots = FloatArray(0)
        keepBackAway()
    }

    /**
     * A thumb that comes down at the edge of the screen would otherwise go back. Android gives an app at
     * most 200 dp of each edge, so it is the lower end, where the thumb is. In landscape the trackpad
     * itself is at the left edge, and there it gets a band too.
     */
    private fun keepBackAway() {
        if (Build.VERSION.SDK_INT < 29) return
        val top = (height - px(200f)).coerceAtLeast(0)
        val bands = ArrayList<Rect>()
        strip()?.let { bands += Rect(it.left.toInt(), top, it.right.toInt(), height) }
        if (host.landscape && host.ui.stripSide != StripSide.LEFT) bands += Rect(0, top, px(32f), height)
        if (bands != systemGestureExclusionRects) systemGestureExclusionRects = bands
    }

    // -------------------------------------------------------------- drawing

    private val painter = KeyPainter(context)
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val path = Path()
    private var dots = FloatArray(0)

    private fun strip(): RectF? = when (host.ui.stripSide) {
        StripSide.RIGHT -> RectF(width - dp(Theme.STRIP_WIDTH), 0f, width.toFloat(), height.toFloat())
        StripSide.LEFT -> RectF(0f, 0f, dp(Theme.STRIP_WIDTH), height.toFloat())
        StripSide.OFF -> null
    }

    override fun onDraw(canvas: Canvas) {
        if (host.editing) drawGrid(canvas)
        // Under the buttons, like its touches.
        strip()?.let { drawStrip(canvas, it) }
        val selected = (host.edit.selection as? Selection.Pad)?.id
        var ring: RectF? = null
        for (button in host.edit.pad) {
            val box = editor.moving?.takeIf { it.id == button.id }
            val bounds = (if (box == null) button else button.copy(x = box.x, y = box.y, width = box.width, height = box.height)).bounds(width, height)
            if (button.id == selected) ring = bounds
            draw(canvas, button, bounds, button.id == selected)
        }
        // Again on top of everything. The selected button may lie under others.
        ring?.let { drawSelection(canvas, it) }
    }

    private fun draw(canvas: Canvas, button: PadButton, bounds: RectF, selected: Boolean) {
        val slot = button.slot
        val state = (slot.steps.singleOrNull() as? BindingStep.Modifier)?.let { host.remote.modifier(it.mask) } ?: ModifierLatch.State.OFF
        painter.draw(canvas, bounds, slot.label.ifEmpty { "·" },
            sub = when (state) { ModifierLatch.State.OFF -> ""; ModifierLatch.State.ARMED -> "next key"; ModifierLatch.State.LOCKED -> "locked" },
            look = when (state) { ModifierLatch.State.OFF -> Look.NORMAL; ModifierLatch.State.ARMED -> Look.ARMED; ModifierLatch.State.LOCKED -> Look.LOCKED },
            shape = Shape.PAD, pressed = button.id in pressed, selected = selected, macro = slot.steps.size > 1)
    }

    /** A dot on every full step. The edges of the buttons snap to them and to the middle between two. */
    private fun drawGrid(canvas: Canvas) {
        val lines = PadGrid.STEPS - 1
        if (dots.isEmpty()) dots = FloatArray(lines * lines * 2) { i ->
            val dot = i / 2
            if (i % 2 == 0) (dot % lines + 1) * width / PadGrid.STEPS.toFloat() else (dot / lines + 1) * height / PadGrid.STEPS.toFloat()
        }
        paint.style = Paint.Style.STROKE; paint.strokeCap = Paint.Cap.ROUND
        paint.strokeWidth = dp(2f); paint.color = Theme.PANEL_LINE
        canvas.drawPoints(dots, paint)
    }

    private fun drawStrip(canvas: Canvas, strip: RectF) {
        val left = strip.left == 0f
        val inner = if (left) strip.right else strip.left
        val outer = if (left) strip.left else strip.right
        paint.style = Paint.Style.FILL
        paint.color = Theme.PANEL
        paint.shader = LinearGradient(inner, 0f, outer, 0f, Theme.fade(Theme.PANEL, if (gestures.onStrip) .5f else 0f),
            Theme.fade(Theme.PANEL, if (gestures.onStrip) 1f else .55f), Shader.TileMode.CLAMP)
        canvas.drawRect(strip, paint)
        paint.shader = null
        paint.style = Paint.Style.STROKE; paint.strokeCap = Paint.Cap.ROUND
        paint.strokeWidth = dp(1f)
        canvas.drawLine(inner, strip.top, inner, strip.bottom, paint)

        // An arrow up and one down, side by side.
        val x = strip.centerX(); val y = strip.centerY()
        val apart = dp(3f); val half = dp(5.5f); val head = dp(2.5f)
        path.rewind()
        path.moveTo(x - apart, y + half); path.lineTo(x - apart, y - half)
        path.moveTo(x - apart - head, y - half + head); path.lineTo(x - apart, y - half); path.lineTo(x - apart + head, y - half + head)
        path.moveTo(x + apart, y - half); path.lineTo(x + apart, y + half)
        path.moveTo(x + apart - head, y + half - head); path.lineTo(x + apart, y + half); path.lineTo(x + apart + head, y + half - head)
        paint.strokeJoin = Paint.Join.ROUND
        paint.strokeWidth = dp(1.2f); paint.color = if (gestures.onStrip) Theme.MUTED else Theme.DIM
        canvas.drawPath(path, paint)
    }

    private fun drawSelection(canvas: Canvas, bounds: RectF) {
        val half = dp(.75f); val radius = dp(Theme.RADIUS_PAD)
        paint.style = Paint.Style.STROKE; paint.strokeWidth = 2 * half; paint.color = Theme.SKY
        canvas.drawRoundRect(bounds.left + half, bounds.top + half, bounds.right - half, bounds.bottom - half, radius, radius, paint)
        val (x, y) = PadEditor.handle(bounds.right, bounds.bottom, width, height, density)
        paint.style = Paint.Style.FILL
        paint.color = Theme.PAD
        canvas.drawCircle(x, y, dp(PadEditor.HANDLE_RADIUS), paint)
        paint.color = Theme.SKY
        canvas.drawCircle(x, y, dp(PadEditor.HANDLE_RADIUS - 3f), paint)
    }
}
