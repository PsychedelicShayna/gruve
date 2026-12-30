package dev.shayna.voiceportal.ui

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import android.os.Bundle
import android.os.SystemClock
import android.text.Editable
import android.text.InputType
import android.text.TextWatcher
import android.util.TypedValue
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.view.ViewGroup
import android.view.accessibility.AccessibilityNodeInfo
import android.view.inputmethod.EditorInfo
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.TextView
import kotlin.math.abs
import kotlin.math.hypot
import kotlin.math.roundToInt
import kotlin.properties.Delegates

/**
 * A key, tile or chip. It acts when the finger comes down, with a tick, because waiting for the lift
 * adds the whole press to every key.
 *
 * Set [fireOnLift] for things that must not happen by brushing them, above all inside a scrolling
 * area: then it acts on the lift, and not at all if the finger left the key or began to scroll.
 *
 * [onHold] runs after [holdMs] on the same spot. A key that already acted on touch-down has then done
 * both. One that fires on lift does only the hold.
 *
 * Repeating is not done here. Call [Host.press] in [onPress] and [Host.release] in [onRelease]; they
 * know which bindings repeat. [SlotKey] does that for you.
 *
 * It draws up to 3 dp outside itself when it is selected, so its parents need clipChildren = false.
 * [KeyGrid] and [FlowRow] have that.
 */
@SuppressLint("ClickableViewAccessibility", "ViewConstructor")
open class KeyButton(context: Context, val shape: Shape = Shape.KEY) : View(context) {
    var label: String by drawn("")
    /** A few small words under the label. */
    var sub: String by drawn("")
    var look: Look by drawn(Look.NORMAL)
    var macro: Boolean by drawn(false)
    /** In sp, if the usual size of the shape does not fit. */
    var textSize: Float by drawn(shape.text)
    /** The painted height in dp, in the middle of the touch area. Null paints all of it. */
    var paintedHeight: Float? by drawn(if (shape == Shape.CHIP) Theme.CHIP_HEIGHT else null)
    /** What a screen reader says instead of [label], if that is a symbol. */
    var spoken: String? = null

    var onPress: (() -> Unit)? = null
    /** Comes exactly once after every touch-down, however the touch ended. */
    var onRelease: (() -> Unit)? = null
    var onHold: (() -> Unit)? = null
        set(value) { field = value; isLongClickable = value != null }
    var fireOnLift = shape == Shape.CHIP
    var holdMs = Theme.HOLD_MS
    /** Fills the key while the hold is counting, for a key where the hold is the action. */
    var showsHold = false

    private val painter = KeyPainter(context)
    private val bounds = RectF()
    private val slop = ViewConfiguration.get(context).scaledTouchSlop
    private var touching = false
    private var held = false
    private var counting = false
    private var downX = 0f
    private var downY = 0f
    private var downAt = 0L

    init {
        isClickable = true
        isLongClickable = false
    }

    private fun <T> drawn(initial: T) = Delegates.observable(initial) { _, old, new ->
        if (old != new) { if (shape == Shape.CHIP) requestLayout(); invalidate() }
    }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val height = when (shape) { Shape.TILE -> Theme.TILE_HEIGHT; Shape.CHIP -> Theme.TOUCH; else -> Theme.KEY_HEIGHT }
        val width = if (shape == Shape.CHIP) Theme.textPaint(context, textSize, typeface = Theme.MEDIUM).measureText(label) + dp(26f) else dp(Theme.TOUCH)
        setMeasuredDimension(resolveSize(width.roundToInt().coerceAtLeast(px(Theme.TOUCH)), widthMeasureSpec), resolveSize(px(height), heightMeasureSpec))
    }

    override fun onDraw(canvas: Canvas) {
        val inset = paintedHeight?.let { ((height - dp(it)) / 2).coerceAtLeast(0f) } ?: 0f
        bounds.set(0f, inset, width.toFloat(), height - inset)
        val progress = if (counting && showsHold) (SystemClock.uptimeMillis() - downAt).toFloat() / holdMs else 0f
        painter.draw(canvas, bounds, label, sub, look, shape, isPressed, isSelected, isEnabled, macro, progress, textSize)
        if (progress > 0f && progress < 1f) postInvalidateOnAnimation()
    }

    override fun drawableStateChanged() { super.drawableStateChanged(); invalidate() }

    /** Asked when a hold is due. False lets it pass in silence, and the key goes on as if there were no [onHold]. */
    protected open fun canHold() = true

    private val hold = Runnable {
        counting = false
        if (touching && !held && isEnabled && canHold()) {
            held = true
            thump()
            onHold?.invoke()
            invalidate()
        }
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        when (event.actionMasked) {
            // A key can switch itself off by its own press. Its touch still has to come to an end.
            MotionEvent.ACTION_DOWN -> if (isEnabled) {
                finish()
                touching = true; held = false
                downX = event.x; downY = event.y; downAt = SystemClock.uptimeMillis()
                isPressed = true
                if (onHold != null) { counting = true; postDelayed(hold, holdMs); invalidate() }
                if (!fireOnLift) { tick(); onPress?.invoke() }
            }
            MotionEvent.ACTION_MOVE -> if (touching) {
                if (hypot(event.x - downX, event.y - downY) > slop) stopCounting()
                if (event.x < -slop || event.y < -slop || event.x > width + slop || event.y > height + slop) finish()
            }
            MotionEvent.ACTION_UP -> if (touching) {
                if (fireOnLift && !held && isEnabled) { tick(); onPress?.invoke() }
                finish()
            }
            MotionEvent.ACTION_CANCEL -> finish()
        }
        return true
    }

    private fun stopCounting() {
        removeCallbacks(hold)
        if (counting) { counting = false; invalidate() }
    }

    private fun finish() {
        stopCounting()
        if (!touching) return
        touching = false; isPressed = false
        onRelease?.invoke()
    }

    override fun onDetachedFromWindow() { finish(); super.onDetachedFromWindow() }

    // Touch does not come here. These are for screen readers, switches and hardware keyboards.
    override fun performClick(): Boolean {
        super.performClick()
        if (!isEnabled) return false
        onPress?.invoke(); onRelease?.invoke()
        return true
    }
    override fun performLongClick(): Boolean {
        val hold = onHold ?: return false
        if (!isEnabled || !canHold()) return false
        hold()
        return true
    }

    override fun getAccessibilityClassName(): CharSequence = "android.widget.Button"
    override fun onInitializeAccessibilityNodeInfo(info: AccessibilityNodeInfo) {
        super.onInitializeAccessibilityNodeInfo(info)
        if (contentDescription == null) info.contentDescription =
            listOf(spoken ?: label, sub, if (macro) "several steps" else "").filter(String::isNotEmpty).joinToString(", ")
    }
}

/** A round chip. [on] says whether it is chosen. It fires on the lift, because chips mostly scroll. */
@SuppressLint("ViewConstructor")
class Chip(context: Context, label: String = "", onTap: (() -> Unit)? = null) : KeyButton(context, Shape.CHIP) {
    var on: Boolean = false
        set(value) { field = value; look = if (value) Look.ARMED else Look.NORMAL }

    init { this.label = label; onPress = onTap }

    override fun onInitializeAccessibilityNodeInfo(info: AccessibilityNodeInfo) {
        super.onInitializeAccessibilityNodeInfo(info)
        info.isCheckable = true; info.isChecked = on
    }
}

/**
 * Children in rows of [columns] equal cells, [rowHeight] dp high and [Theme.GAP] apart, filled from
 * the top left. Its height follows from the number of children.
 */
@SuppressLint("ViewConstructor")
class KeyGrid(context: Context, columns: Int, rowHeight: Float = Theme.KEY_HEIGHT) : ViewGroup(context) {
    var columns: Int = columns
        set(value) { require(value > 0); if (field != value) { field = value; requestLayout() } }
    var rowHeight: Float = rowHeight
        set(value) { if (field != value) { field = value; requestLayout() } }

    init { clipChildren = false; clipToPadding = false }

    private val gap get() = px(Theme.GAP)
    private fun left(column: Int, width: Int) = column * (width + gap) / columns

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val width = MeasureSpec.getSize(widthMeasureSpec)
        val rows = (childCount + columns - 1) / columns
        val row = px(rowHeight)
        for (i in 0 until childCount) getChildAt(i).measure(
            MeasureSpec.makeMeasureSpec((left(i % columns + 1, width) - left(i % columns, width) - gap).coerceAtLeast(0), MeasureSpec.EXACTLY),
            MeasureSpec.makeMeasureSpec(row, MeasureSpec.EXACTLY))
        setMeasuredDimension(width, if (rows == 0) 0 else rows * (row + gap) - gap)
    }

    override fun onLayout(changed: Boolean, l: Int, t: Int, r: Int, b: Int) {
        for (i in 0 until childCount) {
            val child = getChildAt(i)
            val x = left(i % columns, width); val y = i / columns * (px(rowHeight) + gap)
            child.layout(x, y, x + child.measuredWidth, y + child.measuredHeight)
        }
    }
}

/** Children next to each other at their own width, wrapping into more rows. For chips. */
class FlowRow(context: Context) : ViewGroup(context) {
    init { clipChildren = false; clipToPadding = false }

    /** Gives every child its place and returns the height. */
    private fun flow(width: Int, place: (View, Int, Int) -> Unit): Int {
        var x = 0; var y = 0; var row = 0
        for (i in 0 until childCount) {
            val child = getChildAt(i)
            if (child.visibility == GONE) continue
            if (x > 0 && x + child.measuredWidth > width) { x = 0; y += row; row = 0 }
            place(child, x, y)
            x += child.measuredWidth + px(Theme.GAP); row = maxOf(row, child.measuredHeight)
        }
        return y + row
    }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val width = MeasureSpec.getSize(widthMeasureSpec)
        measureChildren(MeasureSpec.makeMeasureSpec(width, MeasureSpec.AT_MOST), MeasureSpec.makeMeasureSpec(0, MeasureSpec.UNSPECIFIED))
        setMeasuredDimension(width, flow(width) { _, _, _ -> })
    }

    override fun onLayout(changed: Boolean, l: Int, t: Int, r: Int, b: Int) {
        flow(width) { child, x, y -> child.layout(x, y, x + child.measuredWidth, y + child.measuredHeight) }
    }
}

/** A line or paragraph of text. */
fun words(context: Context, text: CharSequence = "", size: Float = Theme.TEXT_BODY, color: Int = Theme.MUTED, medium: Boolean = false) =
    TextView(context).apply {
        this.text = text
        setTextSize(TypedValue.COMPLEX_UNIT_SP, size)
        setTextColor(color)
        typeface = if (medium) Theme.MEDIUM else Theme.SANS
        setLineSpacing(0f, 1.15f)
    }

/** The small capitals above a group. */
@SuppressLint("ViewConstructor")
class SectionLabel(context: Context, text: CharSequence) : TextView(context) {
    init {
        this.text = text
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 11f)
        setTextColor(Theme.DIM)
        typeface = Theme.MEDIUM
        letterSpacing = .09f
        isAllCaps = true
        setPadding(px(2f), px(8f), px(2f), px(6f))
        if (android.os.Build.VERSION.SDK_INT >= 28) isAccessibilityHeading = true
    }
}

/**
 * A text field with its name above it and room for an error below. Nothing that is typed here goes
 * into Android's saved state, into autofill or into what the keyboard learns, since it may be a token.
 */
@SuppressLint("ViewConstructor")
class Field(context: Context, label: String, hint: String = "", kind: Kind = Kind.TEXT) : LinearLayout(context) {
    enum class Kind(internal val type: Int) {
        TEXT(InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES),
        /** Several lines. */
        LINES(InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE),
        ADDRESS(InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI),
        NUMBER(InputType.TYPE_CLASS_NUMBER),
        /** Shown as dots. */
        SECRET(InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD),
        /** Names, pins and other text without words. */
        CODE(InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS),
    }

    val input = EditText(context)
    private val name = words(context, label, Theme.TEXT_SMALL)
    private val problem = words(context, "", Theme.TEXT_SMALL, Theme.RED_TEXT)

    var text: String
        get() = input.text.toString()
        set(value) { input.setText(value); input.setSelection(input.text.length) }

    /** Shown in red under the field. Typing clears it. */
    var error: String? = null
        set(value) {
            field = value
            problem.text = value
            problem.visibility = if (value == null) GONE else VISIBLE
            paintSurface()
        }

    var onChange: ((String) -> Unit)? = null

    init {
        orientation = VERTICAL
        input.apply {
            inputType = kind.type
            this.hint = hint
            isSaveEnabled = false
            importantForAutofill = IMPORTANT_FOR_AUTOFILL_NO
            imeOptions = EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING or EditorInfo.IME_FLAG_NO_FULLSCREEN or EditorInfo.IME_FLAG_NO_EXTRACT_UI
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
            setTextColor(Theme.INK); setHintTextColor(Theme.DIM)
            // Setting a password type resets the typeface to monospace.
            typeface = if (kind == Kind.CODE) Theme.MONO else Theme.SANS
            minimumHeight = px(Theme.KEY_HEIGHT)
            setPadding(px(12f), px(8f), px(12f), px(8f))
            gravity = if (kind == Kind.LINES) Gravity.TOP else Gravity.CENTER_VERTICAL
            setOnFocusChangeListener { _, _ -> paintSurface() }
            addTextChangedListener(object : TextWatcher {
                override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
                override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {}
                override fun afterTextChanged(s: Editable) {
                    // Plain "error" would be the one of the EditText, which is never set.
                    if (this@Field.error != null) this@Field.error = null
                    onChange?.invoke(s.toString())
                }
            })
        }
        name.setPadding(px(2f), px(8f), px(2f), px(4f))
        problem.setPadding(px(2f), px(4f), px(2f), 0)
        problem.visibility = GONE
        input.id = View.generateViewId()
        name.labelFor = input.id
        addView(name)
        addView(input, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT))
        addView(problem)
        paintSurface()
    }

    private fun paintSurface() {
        input.background = Theme.surface(context, Theme.KEY,
            when { error != null -> Theme.RED_LINE; input.hasFocus() -> Theme.SKY; else -> Theme.KEY_LINE }, lineWidth = if (input.hasFocus()) 1.5f else 1f)
    }

    /** Shows [message], puts the cursor there and scrolls to it. */
    fun complain(message: String) {
        input.requestFocus()
        error = message
        post { requestRectangleOnScreen(android.graphics.Rect(0, 0, width, height)) }
    }
}

/**
 * A horizontal slider from [from] to [to] in steps of [step]. It can live in a scrolling area: a
 * finger that moves up or down scrolls and changes nothing.
 */
@SuppressLint("ViewConstructor", "ClickableViewAccessibility")
class Slider(context: Context, private val from: Float, private val to: Float, private val step: Float) : View(context) {
    /** Called for every new step while the finger moves. */
    var onChange: ((Float) -> Unit)? = null
    /** Turns the value into words for a screen reader. */
    var spoken: (Float) -> String = { it.toString() }

    var value: Float = from
        set(new) {
            val next = (from + ((new - from) / step).roundToInt() * step).coerceIn(from, to)
            if (next != field) { field = next; invalidate() }
        }

    private val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply { strokeCap = Paint.Cap.ROUND }
    private val slop = ViewConfiguration.get(context).scaledTouchSlop
    private val inset get() = dp(12f)
    private var downX = 0f
    private var downY = 0f
    private var sliding = false

    init { isFocusable = true; importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_YES }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) =
        setMeasuredDimension(getDefaultSize(px(160f), widthMeasureSpec), resolveSize(px(Theme.TOUCH), heightMeasureSpec))

    override fun onDraw(canvas: Canvas) {
        val y = height / 2f
        val x = inset + (width - 2 * inset) * (value - from) / (to - from)
        paint.strokeWidth = dp(4f)
        paint.color = Theme.UNLIT; canvas.drawLine(inset, y, width - inset, y, paint)
        paint.color = Theme.MINT; canvas.drawLine(inset, y, x, y, paint)
        canvas.drawCircle(x, y, dp(if (sliding) 11f else 9f), paint)
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> { downX = event.x; downY = event.y; sliding = false }
            MotionEvent.ACTION_MOVE -> {
                val dx = abs(event.x - downX)
                if (!sliding && dx > slop && dx > abs(event.y - downY)) {
                    sliding = true
                    parent?.requestDisallowInterceptTouchEvent(true)
                }
                if (sliding) slide(event.x)
            }
            MotionEvent.ACTION_UP -> {
                if (sliding || hypot(event.x - downX, event.y - downY) <= slop) slide(event.x)
                sliding = false; invalidate()
            }
            MotionEvent.ACTION_CANCEL -> { sliding = false; invalidate() }
        }
        return true
    }

    private fun slide(x: Float) = change(from + (to - from) * (x - inset) / (width - 2 * inset).coerceAtLeast(1f))

    private fun change(next: Float): Boolean {
        val before = value
        value = next
        if (value == before) return false
        tick()
        onChange?.invoke(value)
        return true
    }

    override fun getAccessibilityClassName(): CharSequence = "android.widget.SeekBar"
    override fun onInitializeAccessibilityNodeInfo(info: AccessibilityNodeInfo) {
        super.onInitializeAccessibilityNodeInfo(info)
        info.text = spoken(value)
        if (value > from) info.addAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_SCROLL_BACKWARD)
        if (value < to) info.addAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_SCROLL_FORWARD)
    }
    override fun performAccessibilityAction(action: Int, arguments: Bundle?): Boolean = when (action) {
        AccessibilityNodeInfo.ACTION_SCROLL_BACKWARD -> change(value - step)
        AccessibilityNodeInfo.ACTION_SCROLL_FORWARD -> change(value + step)
        else -> super.performAccessibilityAction(action, arguments)
    }
}
