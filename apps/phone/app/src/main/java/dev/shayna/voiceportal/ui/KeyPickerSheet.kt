package dev.shayna.voiceportal.ui

import android.annotation.SuppressLint
import android.content.Context
import android.content.res.Configuration
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Rect
import android.graphics.RectF
import android.text.SpannableString
import android.text.style.TypefaceSpan
import android.view.View
import android.view.ViewGroup
import android.widget.HorizontalScrollView
import android.widget.LinearLayout
import android.widget.ScrollView
import dev.shayna.voiceportal.BindingStep
import dev.shayna.voiceportal.KeyCatalog
import dev.shayna.voiceportal.KeyMode
import dev.shayna.voiceportal.KeyRows
import kotlin.math.roundToInt

/** Every key of [dev.shayna.voiceportal.KeyCatalog] on a keyboard, for one key step with its modifiers. */
object KeyPickerSheet {
    /** [initial] is the key to begin with, if there is one. [onPick] is called for every key that is tried, and the sheet stays open until it is closed. */
    fun open(host: Host, title: String, initial: BindingStep.Key?, onPick: (BindingStep.Key) -> Unit) =
        KeyPicker(host, title, initial, onPick = onPick).open()
}

/**
 * The key picker with everything the binding sheet needs from it.
 *
 * What stays the same for all sections is at the bottom, where the thumb is: the sections, the
 * modifiers and the button that ends it. So nothing there moves when a section with more rows opens.
 * What a key is called is at the top, where the hand does not cover it.
 *
 * In landscape that would leave less than one row of keys, so the fixed parts go to the right of them
 * and the sections into one row above.
 */
internal class KeyPicker(
    private val host: Host,
    title: String,
    initial: BindingStep.Key?,
    /** Offered under the keys, as "Default: Ctrl+B". */
    default: BindingStep.Key? = null,
    /** Offer to keep the key down or to let it go, for a step in a longer binding. */
    withModes: Boolean = false,
    /** What the button at the bottom says. Asked again after every key. */
    private val finishLabel: () -> String = { "Done" },
    private val onFinish: (Sheet) -> Unit = Sheet::close,
    mayLeave: (Sheet) -> Boolean = { true },
    onClosed: () -> Unit = {},
    private val onPick: (BindingStep.Key) -> Unit,
) {
    private val context: Context = host.context
    private var key: Int? = initial?.key
    private var mods = initial?.mods ?: 0
    private var mode = initial?.mode ?: KeyMode.TAP

    private val chord = words(context, size = 18f, color = Theme.INK, medium = true).apply { maxLines = 1; ellipsize = android.text.TextUtils.TruncateAt.END }
    private val about = words(context, size = Theme.TEXT_SMALL).apply { maxLines = 2; ellipsize = android.text.TextUtils.TruncateAt.END }
    private val board = KeyPickerBoard(context) { id -> key = id; picked() }
    private val sideways = Sideways(context, board)
    /** The keys and what belongs to them. It takes the height it needs, and gives way if there is less. */
    private val down = ScrollView(context).apply { isVerticalScrollBarEnabled = false }
    private val scrolled = column()
    private val note = words(context, size = Theme.TEXT_SMALL, color = Theme.DIM).apply { setPadding(px(2f), px(8f), px(2f), 0) }

    private val tabs = KeyRows.sections.keys.associateWith { name -> Chip(context, name) { show(name) }.apply { paintedHeight = 42f } }
    private val modifiers = listOf(1, 2, 4, 8).associateWith { bit ->
        KeyButton(context).apply { label = KeyRows.modifiers(bit); onPress = { mods = mods xor bit; if (key == null) draw() else picked() } }
    }
    private val modes = mapOf(KeyMode.TAP to "Tap it", KeyMode.PRESS to "Press and keep down", KeyMode.RELEASE to "Let go").mapValues { (value, text) ->
        Chip(context, text) { mode = value; if (key == null) draw() else picked() }
    }
    private val finish: KeyButton = KeyButton(context).apply { look = Look.PRIMARY; fireOnLift = true; onPress = { onFinish(sheet) } }

    private val details = column().apply {
        chord.setPadding(px(2f), 0, px(2f), 0)
        about.setPadding(px(2f), 0, px(2f), px(8f))
        about.accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
        add(chord); add(about)
    }
    private val sections = KeyGrid(context, tabs.size / 2, Theme.TOUCH).apply { tabs.values.forEach(::addView) }
    private val latches = KeyGrid(context, modifiers.size).apply { modifiers.values.forEach(::addView) }
    /** What only some callers want. It is under the keys and scrolls with them. */
    private val options = column().apply {
        if (withModes) {
            add(SectionLabel(context, "In this step"))
            add(FlowRow(context).apply { modes.values.forEach(::addView) })
        }
        if (default != null) add(FlowRow(context).apply {
            addView(Chip(context, "Default: ${KeyRows.chord(default.key, default.mods)}") {
                key = default.key; mods = default.mods; mode = default.mode
                KeyRows.sectionOf(default.key)?.let(::show)
                picked()
            })
        })
    }

    private var wide: Boolean? = null
    private val body = object : LinearLayout(context) {
        // Rotation keeps the activity and an open sheet.
        override fun onConfigurationChanged(newConfig: Configuration) {
            super.onConfigurationChanged(newConfig)
            arrange(newConfig.orientation == Configuration.ORIENTATION_LANDSCAPE)
        }
    }.apply { down.addView(scrolled) }
    private val sheet: Sheet = Sheet(title, body, scrolls = false, mayLeave = mayLeave, onClosed = onClosed)

    fun open() {
        arrange(host.landscape)
        show(key?.let(KeyRows::sectionOf) ?: KeyRows.sections.keys.first())
        draw()
        host.openSheet(sheet)
    }

    private fun arrange(wide: Boolean) {
        if (this.wide == wide) return
        this.wide = wide
        for (view in listOf(details, down, sections, latches, finish, sideways, note, options)) (view.parent as? ViewGroup)?.removeView(view)
        body.removeAllViews()
        scrolled.add(sideways); scrolled.add(note); scrolled.add(options)
        if (wide) {
            body.orientation = LinearLayout.HORIZONTAL
            sections.columns = tabs.size
            latches.columns = modifiers.size / 2
            body.addView(column().apply {
                add(HorizontalScrollView(context).apply {
                    isHorizontalScrollBarEnabled = false
                    addView(LinearLayout(context).apply { addView(sections, LinearLayout.LayoutParams(px(tabs.size * TAB_WIDTH), ViewGroup.LayoutParams.WRAP_CONTENT)) })
                }, bottom = Theme.GAP)
                addView(down, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
            }, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
            body.addView(column().apply {
                // On a very low screen the second line gives way, and not a button.
                addView(details, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
                add(latches, bottom = Theme.GAP)
                addView(finish, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, px(Theme.KEY_HEIGHT)))
            }, LinearLayout.LayoutParams(context.px(SIDE_WIDTH), ViewGroup.LayoutParams.WRAP_CONTENT).apply { leftMargin = context.px(12f) })
        } else {
            body.orientation = LinearLayout.VERTICAL
            sections.columns = tabs.size / 2
            latches.columns = modifiers.size
            body.add(details)
            body.addView(down, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply { bottomMargin = context.px(12f) })
            body.add(sections, bottom = Theme.GAP)
            body.addView(LinearLayout(context).apply {
                addView(latches, LinearLayout.LayoutParams(0, px(Theme.KEY_HEIGHT), 2.9f))
                addView(finish, LinearLayout.LayoutParams(0, px(Theme.KEY_HEIGHT), 1f).apply { leftMargin = px(12f) })
            }, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT))
        }
    }

    // It has to clip: a scrolling view paints beyond its own edges if its parent lets it.
    private fun column() = LinearLayout(context).apply { orientation = LinearLayout.VERTICAL }
    private fun LinearLayout.add(view: View, bottom: Float = 0f) =
        addView(view, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply { bottomMargin = context.px(bottom) })

    private fun show(section: String) {
        board.show(section)
        tabs.forEach { (name, tab) -> tab.on = name == section }
        note.text = NOTES[section]
        note.visibility = if (note.text.isEmpty()) View.GONE else View.VISIBLE
        board.picked = key
        val chosen = key?.let(board::viewOf)
        sideways.scrollTo(0, 0); down.scrollTo(0, 0)
        // The keys have their places only after the next layout.
        board.post { for (view in listOfNotNull(tabs[section], chosen)) view.requestRectangleOnScreen(Rect(0, 0, view.width, view.height), true) }
    }

    private fun picked() {
        onPick(BindingStep.Key(key ?: return, mods, mode))
        draw()
    }

    private fun draw() {
        val id = key
        board.picked = id
        modifiers.forEach { (bit, button) -> button.look = if (mods and bit != 0) Look.ARMED else Look.NORMAL }
        modes.forEach { (value, chip) -> chip.on = value == mode }
        finish.label = finishLabel()
        finish.isEnabled = id != null
        chord.text = when {
            id != null -> KeyRows.chord(id, mods)
            mods != 0 -> "${KeyRows.modifiers(mods)}+…"
            else -> "Choose a key"
        }
        about.text = if (id == null) "The keyboard stays open, so you can try several." else {
            val name = KeyRows.name(id)
            // What the computer calls it, unless that says the same again.
            val keysym = KeyCatalog.keys.getOrNull(id - 1)?.keysym?.takeUnless { it.equals(name, ignoreCase = true) }
            val code = listOfNotNull(keysym, "ID $id").joinToString(" · ")
            SpannableString("$name · $code").apply { setSpan(TypefaceSpan("monospace"), length - code.length, length, 0) }
        }
    }

    private companion object {
        /** The fixed parts in landscape. */
        const val SIDE_WIDTH = 176f
        const val TAB_WIDTH = 88f
        val NOTES = mapOf(
            "Keypad" to "The keys on the right always move the cursor. Those on the left type digits, or do what the small word says when Num Lock is off on the computer.",
            "Modifiers" to "These press the modifier by itself. To combine one with another key, use the Ctrl, Alt, Shift and Super that are always there.",
        )
    }
}

/** The keys of one section. Each is a view of its own, so that a screen reader finds it. */
@SuppressLint("ViewConstructor")
internal class KeyPickerBoard(context: Context, private val onKey: (Int) -> Unit) : ViewGroup(context) {
    private var rows: List<List<Int>> = emptyList()
    private var layout: KeyPickerLayout? = null
    /** The width of what is visible at once, in pixels. */
    var available = 0
        set(value) { if (field != value) { field = value; requestLayout() } }

    var picked: Int? = null
        set(value) {
            field = value
            for (i in 0 until childCount) (getChildAt(i) as PickerKey).let { it.look = if (it.key == value) Look.ARMED else Look.NORMAL; it.isSelected = it.key == value }
        }

    fun show(section: String) {
        val next = KeyRows.sections.getValue(section)
        if (next === rows) return
        rows = next
        removeAllViews()
        for (place in KeyRows.places(rows)) addView(PickerKey(context, place.id).apply { onPress = { onKey(key) } })
    }

    fun viewOf(key: Int): View? = (0 until childCount).map(::getChildAt).firstOrNull { (it as PickerKey).key == key }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val density = dp(1f)
        val next = KeyPickerLayout(rows, available / density).also { layout = it }
        next.cells.forEachIndexed { i, cell ->
            getChildAt(i).measure(MeasureSpec.makeMeasureSpec((cell.right * density).roundToInt() - (cell.left * density).roundToInt(), MeasureSpec.EXACTLY),
                MeasureSpec.makeMeasureSpec((cell.bottom * density).roundToInt() - (cell.top * density).roundToInt(), MeasureSpec.EXACTLY))
        }
        setMeasuredDimension(maxOf((next.width * density).roundToInt(), available), (next.height * density).roundToInt())
    }

    override fun onLayout(changed: Boolean, l: Int, t: Int, r: Int, b: Int) {
        val density = dp(1f)
        val next = layout ?: return
        val start = ((width - next.width * density) / 2).roundToInt().coerceAtLeast(0)
        next.cells.forEachIndexed { i, cell ->
            val child = getChildAt(i)
            val x = start + (cell.left * density).roundToInt(); val y = (cell.top * density).roundToInt()
            child.layout(x, y, x + child.measuredWidth, y + child.measuredHeight)
        }
    }
}

/** A key of the board. It takes the touches of its whole cell and is painted a little smaller. */
@SuppressLint("ViewConstructor")
private class PickerKey(context: Context, val key: Int) : KeyButton(context) {
    private val painter = KeyPainter(context)
    private val body = RectF()
    private val small = KeyRows.small(key)
    private val large = Theme.textPaint(context, 17f, typeface = Theme.MEDIUM).apply { textAlign = Paint.Align.CENTER }
    private val word = Theme.textPaint(context, Theme.TEXT_TINY).apply { textAlign = Paint.Align.CENTER }

    init {
        label = KeyRows.legend(key)
        contentDescription = KeyRows.name(key)
        // The board scrolls in both directions.
        fireOnLift = true
    }

    override fun onDraw(canvas: Canvas) {
        body.set(0f, 0f, width.toFloat(), height.toFloat())
        body.inset(dp(2f), dp(2f))
        painter.draw(canvas, body, if (small.isEmpty()) label else "", look = look, pressed = isPressed, enabled = isEnabled)
        if (small.isEmpty()) return
        large.color = look.text
        canvas.drawMiddle(label, body.centerX(), body.centerY() - sp(6f), large)
        // The word says which of two similar marks this is, so it gets narrower before it loses letters.
        val room = body.width() - dp(4f)
        word.color = if (look == Look.NORMAL) Theme.MUTED else look.soft
        word.textSize = sp(Theme.TEXT_TINY)
        val wide = word.measureText(small)
        if (wide > room) word.textSize = (word.textSize * room / wide).coerceAtLeast(sp(7.5f))
        canvas.drawMiddle(word.cut(small, room), body.centerX(), body.centerY() + sp(11f), word)
    }
}

/** Lets a section scroll sideways that is wider than the screen, and shows by a faded edge that there is more. */
@SuppressLint("ViewConstructor")
private class Sideways(context: Context, private val board: KeyPickerBoard) : HorizontalScrollView(context) {
    init {
        isHorizontalScrollBarEnabled = false
        isHorizontalFadingEdgeEnabled = true
        setFadingEdgeLength(px(28f))
        overScrollMode = OVER_SCROLL_NEVER
        addView(board, LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT))
    }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        board.available = MeasureSpec.getSize(widthMeasureSpec)
        super.onMeasure(widthMeasureSpec, heightMeasureSpec)
    }
}
