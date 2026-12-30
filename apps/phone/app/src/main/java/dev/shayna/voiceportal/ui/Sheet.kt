package dev.shayna.voiceportal.ui

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.InputMethodManager
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.ScrollView

/**
 * One level of the bottom sheet. Open it with [Host.openSheet]. Opening another one on top makes a
 * further level: the header then shows "Back", and Back goes to this one, which is still as it was.
 *
 * [body] gets the full width of the sheet inside [Theme.SIDE], and scrolls if it is too high. Set
 * [scrolls] to false for a body that scrolls by itself; it then has to cope with less height than it
 * wants. [footer] stays under the body, next to the thumb. [action] is the button at the top right.
 */
class Sheet(
    title: String,
    val body: View,
    val scrolls: Boolean = true,
    val footer: View? = null,
    action: String? = null,
    /** For [action]. It does not close the sheet by itself: call [close], or [Host.closeSheets] for all levels. */
    val onAction: (Sheet) -> Unit = {},
    /** Asked before the user leaves this level, by Back, by its button or by a tap beside the sheet. False keeps it open, to ask about unsaved input. */
    val mayLeave: (Sheet) -> Boolean = { true },
    /** After it is gone, however that happened. */
    val onClosed: () -> Unit = {},
) {
    var title: String = title
        set(value) { field = value; stack?.drawHeader() }
    /** Null hides the button. */
    var action: String? = action
        set(value) { field = value; stack?.drawHeader() }
    var actionEnabled: Boolean = true
        set(value) { field = value; stack?.drawHeader() }

    internal var stack: SheetStack? = null
    internal var level: View? = null
    val isOpen: Boolean get() = stack != null

    /** Closes this level, and every one that was opened on top of it. Does not ask [mayLeave]. */
    fun close() { stack?.close(this) }
}

/**
 * Shows the levels of the bottom sheet over everything else, with a scrim on the rest. All levels
 * share one surface, so there is never a sheet behind a sheet.
 */
@SuppressLint("ViewConstructor", "ClickableViewAccessibility")
class SheetStack(context: Context) : FrameLayout(context) {
    /** The first level opened or the last one closed. */
    var onOpenChanged: (Boolean) -> Unit = {}

    private val levels = ArrayList<Sheet>()
    val isOpen: Boolean get() = levels.isNotEmpty()

    private val leave = KeyButton(context).apply { textSize = Theme.TEXT_BODY; paintedHeight = 38f; fireOnLift = true; onPress = { back() } }
    private val heading = words(context, size = 15f, color = Theme.INK, medium = true).apply { maxLines = 2; ellipsize = android.text.TextUtils.TruncateAt.END }
    private val act = KeyButton(context).apply {
        look = Look.PRIMARY; textSize = Theme.TEXT_BODY; paintedHeight = 38f; fireOnLift = true
        onPress = { levels.lastOrNull()?.let { it.onAction(it) } }
    }
    private val content = FrameLayout(context)
    private val panel = Panel()
    private var bottomEdge = 0
    private var topEdge = 0

    init {
        visibility = GONE
        setBackgroundColor(Theme.SCRIM)
        val header = LinearLayout(context).apply {
            gravity = Gravity.CENTER_VERTICAL
            setPadding(px(Theme.SIDE), px(8f), px(Theme.SIDE), px(4f))
            addView(leave, LinearLayout.LayoutParams(px(74f), px(Theme.TOUCH)))
            addView(heading, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f).apply { setMargins(px(12f), 0, px(12f), 0) })
            addView(act, LinearLayout.LayoutParams(px(84f), px(Theme.TOUCH)))
        }
        panel.addView(header, LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT))
        panel.addView(content, LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT))
        addView(panel, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT, Gravity.BOTTOM or Gravity.CENTER_HORIZONTAL))
    }

    /** What Android's bars, the camera and the phone keyboard take. */
    fun setEdges(edges: Box) {
        topEdge = edges.top; bottomEdge = edges.bottom
        setPadding(edges.left, 0, edges.right, 0)
        // The surface reaches down behind the navigation bar, and its content stays above it.
        panel.setPadding(0, 0, 0, edges.bottom)
        requestLayout()
    }

    fun open(sheet: Sheet) {
        if (sheet.isOpen) return
        val first = levels.isEmpty()
        dropFocus()
        levels.lastOrNull()?.level?.visibility = GONE
        // This one clips: the end of a long body would otherwise show around the footer. The padding
        // of the areas inside leaves room for the ring around a selected key.
        val level = LinearLayout(context).apply { orientation = LinearLayout.VERTICAL }
        val body = if (sheet.scrolls) ScrollView(context).apply {
            isVerticalScrollBarEnabled = false
            clipToPadding = false
            setPadding(px(Theme.SIDE), px(4f), px(Theme.SIDE), px(12f))
            addView(sheet.body, ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT))
        } else FrameLayout(context).apply {
            setPadding(px(Theme.SIDE), px(4f), px(Theme.SIDE), px(8f))
            clipChildren = false; clipToPadding = false
            addView(sheet.body, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT))
        }
        // A weight without a fixed height: the body takes what it needs, and gives way to the footer.
        level.addView(body, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        sheet.footer?.let { footer ->
            level.addView(FrameLayout(context).apply {
                setPadding(px(Theme.SIDE), px(Theme.GAP), px(Theme.SIDE), px(Theme.SIDE))
                clipChildren = false; clipToPadding = false
                addView(footer, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT))
            }, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT))
        }
        sheet.stack = this; sheet.level = level
        levels += sheet
        content.addView(level, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT))
        drawHeader()
        if (first) {
            visibility = VISIBLE
            onOpenChanged(true)
            panel.animate().cancel()
            panel.translationY = dp(56f); panel.alpha = 0f
            panel.animate().translationY(0f).alpha(1f).setDuration(SLIDE_MS).start()
        }
    }

    /** One level back, if the level allows it. False if no sheet is open. */
    fun back(): Boolean {
        val top = levels.lastOrNull() ?: return false
        if (top.mayLeave(top)) close(top)
        return true
    }

    fun closeAll() { levels.firstOrNull()?.let(::close) }

    internal fun close(sheet: Sheet) {
        val from = levels.indexOf(sheet)
        if (from < 0) return
        dropFocus()
        val gone = levels.subList(from, levels.size).toList().asReversed()
        for (old in gone) {
            levels -= old
            content.removeView(old.level)
            // A body can be used again in another sheet.
            (old.body.parent as? ViewGroup)?.removeView(old.body)
            (old.footer?.parent as? ViewGroup)?.removeView(old.footer)
            old.stack = null; old.level = null
        }
        levels.lastOrNull()?.level?.visibility = VISIBLE
        if (levels.isEmpty()) {
            panel.animate().cancel()
            visibility = GONE
            onOpenChanged(false)
        } else drawHeader()
        gone.forEach { it.onClosed() }
    }

    internal fun drawHeader() {
        val top = levels.lastOrNull() ?: return
        leave.label = if (levels.size > 1) "‹ Back" else "Close"
        heading.text = top.title
        act.visibility = if (top.action == null) GONE else VISIBLE
        act.label = top.action.orEmpty()
        act.isEnabled = top.actionEnabled
    }

    /** The phone keyboard belongs to a field of one level and must not outlive it. */
    private fun dropFocus() {
        val focused = findFocus() ?: return
        context.getSystemService(InputMethodManager::class.java).hideSoftInputFromWindow(windowToken, 0)
        focused.clearFocus()
    }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        // A strip of what is behind stays visible above the sheet, to see where it ends and to tap it away.
        panel.limit = MeasureSpec.getSize(heightMeasureSpec) - topEdge - px(Theme.TOUCH)
        super.onMeasure(widthMeasureSpec, heightMeasureSpec)
    }

    private var beside = false
    override fun onTouchEvent(event: MotionEvent): Boolean {
        // Only touches beside the panel arrive here, and none may reach the trackpad behind.
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> beside = true
            MotionEvent.ACTION_CANCEL -> beside = false
            MotionEvent.ACTION_UP -> { if (beside) back(); beside = false }
        }
        return true
    }

    /** The surface: brighter than everything behind it, with a line along its edge. */
    private inner class Panel : LinearLayout(context) {
        var limit = 0
        private val fill = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Theme.SHEET }
        private val line = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Theme.SHEET_LINE; style = Paint.Style.STROKE; strokeWidth = dp(1f) }
        private val shape = RectF()

        init { orientation = VERTICAL; setWillNotDraw(false) }

        // A touch between the controls is not a touch beside the sheet.
        override fun onTouchEvent(event: MotionEvent) = true

        override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
            val width = MeasureSpec.getSize(widthMeasureSpec).coerceAtMost(px(MAX_WIDTH))
            super.onMeasure(MeasureSpec.makeMeasureSpec(width, MeasureSpec.EXACTLY), MeasureSpec.makeMeasureSpec(limit.coerceAtLeast(0), MeasureSpec.AT_MOST))
        }

        override fun onDraw(canvas: Canvas) {
            val radius = dp(Theme.RADIUS_SHEET)
            val half = line.strokeWidth / 2
            // The lower corners lie below the edge of the screen.
            shape.set(half, half, width - half, height + 2 * radius)
            canvas.drawRoundRect(shape, radius, radius, fill)
            canvas.drawRoundRect(shape, radius, radius, line)
        }
    }

    private companion object {
        const val SLIDE_MS = 180L
        /** On a wide screen a sheet over the full width would tear its content apart. */
        const val MAX_WIDTH = 640f
    }
}

/** A question or a message with one button, for things that cannot be undone or need an explanation. Going back is "no". */
fun Host.ask(title: String, text: String, action: String, look: Look = Look.PRIMARY, onYes: () -> Unit) {
    lateinit var sheet: Sheet
    val yes = KeyButton(context).apply { label = action; this.look = look; fireOnLift = true; onPress = { sheet.close(); onYes() } }
    sheet = Sheet(title, words(context, text, 14f, Theme.INK), footer = yes)
    openSheet(sheet)
}
