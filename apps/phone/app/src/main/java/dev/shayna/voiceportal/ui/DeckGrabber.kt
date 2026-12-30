package dev.shayna.voiceportal.ui

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Rect
import android.os.Build
import android.os.Bundle
import android.view.MotionEvent
import android.view.VelocityTracker
import android.view.View
import android.view.ViewConfiguration
import android.view.accessibility.AccessibilityNodeInfo
import android.view.accessibility.AccessibilityNodeInfo.AccessibilityAction

/**
 * The handle of the deck: its title, the bar to pull it by, and a dot for every page. It tells
 * [Moves] what the finger does and changes nothing by itself.
 */
@SuppressLint("ViewConstructor")
internal class DeckGrabber(context: Context, private val moves: Moves) : View(context) {
    interface Moves {
        /** [onTitle] if the finger was on the left half, where the title is. */
        fun tapped(onTitle: Boolean)
        /** The finger begins to go up or down. False if the deck cannot be pulled now. */
        fun pullStarted(): Boolean
        /** How far down the finger is since then, in pixels. */
        fun pulled(down: Float)
        /** [speed] in dp per second, up is positive. */
        fun letGo(speed: Float)
        /** Android took the touch away. */
        fun pullLost()
        /** The finger goes sideways, so many pixels to the right by now. Only with more than one page. */
        fun slid(right: Float)
        /** The page to turn to: 1 next, -1 previous, 0 stay. */
        fun slideEnded(step: Int)
    }

    var title = ""
        set(value) { if (field != value) { field = value; invalidate() } }
    /** A tap on the title opens something. Its colour says so. */
    var titleOpens = false
        set(value) { if (field != value) { field = value; invalidate() } }
    /** Whether there is a height to change. Without one there is no bar either. */
    var pullable = true
        set(value) { if (field != value) { field = value; invalidate() } }
    var pages = 1
        set(value) { if (field != value) { field = value; keepBackGestureAway(); invalidate() } }
    var page = 0
        set(value) { if (field != value) { field = value; invalidate() } }

    private val label = Theme.textPaint(context, Theme.TEXT_CHIP, typeface = Theme.MEDIUM)
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val slop = ViewConfiguration.get(context).scaledTouchSlop.toFloat()

    init { isClickable = true }

    override fun onDraw(canvas: Canvas) {
        val y = height / 2f + dp(4f)
        val middle = width / 2f
        if (pullable) {
            paint.color = Theme.UNLIT
            canvas.drawRoundRect(middle - dp(21f), dp(8f), middle + dp(21f), dp(12.5f), dp(Theme.RADIUS_SMALL), dp(Theme.RADIUS_SMALL), paint)
        }
        label.color = if (titleOpens) Theme.INK else Theme.MUTED
        val end = width - dp(14f)
        val dots = if (pages > 1) dp(11f) * pages - dp(5f) else 0f
        // Title and dots each have one side of the bar. So many pages that the dots do not fit are counted.
        val room = middle - dp(41f)
        val count = if (dots > room) "${page + 1} / $pages" else null
        val used = if (count == null) dots else label.measureText(count)
        canvas.drawMiddle(label.cut(title, if (pullable) room else end - used - dp(24f)), dp(14f), y, label)
        if (count != null) canvas.drawMiddle(count, end - used, y, label)
        else if (pages > 1) for (i in 0 until pages) {
            paint.color = if (i == page) Theme.MINT else Theme.UNLIT
            canvas.drawCircle(end - used + dp(3f) + i * dp(11f), y, dp(3f), paint)
        }
    }

    // -------------------------------------------------------------- touch

    private enum class Doing { NOTHING, DECIDING, PULLING, SLIDING }
    private var doing = Doing.NOTHING
    private var onTitle = false
    /** Positions on the screen, because the grabber itself moves with the finger. */
    private var downX = 0f
    private var fromX = 0f
    private var fromY = 0f
    private var tracker: VelocityTracker? = null

    @SuppressLint("ClickableViewAccessibility") // performClick is for screen readers, touch never needs it.
    override fun onTouchEvent(event: MotionEvent): Boolean {
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                finish()
                doing = Doing.DECIDING
                onTitle = event.x < width / 2f - dp(28f)
                downX = event.rawX; fromX = downX; fromY = event.rawY
                tracker = VelocityTracker.obtain()
                track(event)
            }
            MotionEvent.ACTION_MOVE -> { track(event); move(event.rawX, event.rawY) }
            // A second finger changes nothing. The first one decides when it is over.
            MotionEvent.ACTION_POINTER_UP -> if (event.actionIndex == 0) end(event)
            MotionEvent.ACTION_UP -> { track(event); end(event) }
            MotionEvent.ACTION_CANCEL -> {
                when (doing) {
                    Doing.PULLING -> moves.pullLost()
                    Doing.SLIDING -> moves.slideEnded(0)
                    else -> Unit
                }
                finish()
            }
        }
        return true
    }

    private fun move(x: Float, y: Float) {
        when (doing) {
            Doing.DECIDING -> {
                val axis = dragAxis(x - fromX, y - fromY, slop) ?: return
                // Counting from here on, so that the deck does not jump by the way it took to decide.
                fromX = x; fromY = y
                doing = when (axis) {
                    Axis.UPRIGHT -> if (pullable && moves.pullStarted()) Doing.PULLING else Doing.NOTHING
                    Axis.SIDEWAYS -> if (pages > 1) Doing.SLIDING else Doing.NOTHING
                }
            }
            Doing.PULLING -> moves.pulled(y - fromY)
            Doing.SLIDING -> moves.slid(x - fromX)
            Doing.NOTHING -> Unit
        }
    }

    private fun end(event: MotionEvent) {
        val was = doing
        var right = 0f; var up = 0f
        tracker?.run {
            computeCurrentVelocity(1_000)
            right = xVelocity / dp(1f); up = -yVelocity / dp(1f)
        }
        val across = (event.rawX - downX) / dp(1f)
        finish()
        when (was) {
            Doing.DECIDING -> moves.tapped(onTitle)
            Doing.PULLING -> moves.letGo(up)
            Doing.SLIDING -> moves.slideEnded(pageStep(across, right))
            Doing.NOTHING -> Unit
        }
    }

    private fun finish() {
        doing = Doing.NOTHING
        tracker?.recycle()
        tracker = null
    }

    /** Measured inside this view, a finger that pulls the deck along would seem to stand still. */
    private fun track(event: MotionEvent) {
        val onScreen = MotionEvent.obtain(event)
        onScreen.offsetLocation(event.rawX - event.x, event.rawY - event.y)
        tracker?.addMovement(onScreen)
        onScreen.recycle()
    }

    override fun onLayout(changed: Boolean, left: Int, top: Int, right: Int, bottom: Int) {
        super.onLayout(changed, left, top, right, bottom)
        if (changed) keepBackGestureAway()
    }

    /** A swipe for the next page often begins at the edge of the screen, where Android takes it for Back. */
    private fun keepBackGestureAway() {
        if (Build.VERSION.SDK_INT >= 29) systemGestureExclusionRects = if (pages > 1) listOf(Rect(0, 0, width, height)) else emptyList()
    }

    // ------------------------------------------------------ screen readers

    /** How far the deck is up, in words. */
    var spokenHeight = ""

    override fun performClick(): Boolean { super.performClick(); moves.tapped(false); return true }
    override fun performLongClick(): Boolean { if (titleOpens) moves.tapped(true); return titleOpens }

    override fun getAccessibilityClassName(): CharSequence = "android.widget.Button"
    override fun onInitializeAccessibilityNodeInfo(info: AccessibilityNodeInfo) {
        super.onInitializeAccessibilityNodeInfo(info)
        info.contentDescription = listOf(title, if (pages > 1) "page ${page + 1} of $pages" else "", spokenHeight)
            .filter(String::isNotEmpty).joinToString(", ")
        if (titleOpens) info.addAction(AccessibilityAction(AccessibilityNodeInfo.ACTION_LONG_CLICK, "Settings"))
        if (pages > 1) { info.addAction(AccessibilityAction.ACTION_SCROLL_FORWARD); info.addAction(AccessibilityAction.ACTION_SCROLL_BACKWARD) }
    }

    override fun performAccessibilityAction(action: Int, arguments: Bundle?): Boolean {
        val step = when (action) {
            AccessibilityNodeInfo.ACTION_SCROLL_FORWARD -> 1
            AccessibilityNodeInfo.ACTION_SCROLL_BACKWARD -> -1
            else -> return super.performAccessibilityAction(action, arguments)
        }
        if (pages < 2) return false
        moves.slideEnded(step)
        return true
    }
}
