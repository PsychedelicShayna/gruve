package dev.shayna.voiceportal.ui

import android.animation.ValueAnimator
import android.annotation.SuppressLint
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import android.view.View
import android.view.ViewGroup
import android.view.animation.PathInterpolator
import android.widget.FrameLayout
import android.widget.ScrollView
import dev.shayna.voiceportal.Detent
import dev.shayna.voiceportal.FaceId
import dev.shayna.voiceportal.RemoteKeyboardView
import kotlin.math.roundToInt

/**
 * The drawer under the trackpad: a grabber, and the [Face] of [Host.face] at the height of [Host.detent].
 *
 * It keeps no state of its own except a drag and a movement that is under way. [refresh] reads face,
 * detent, typing, editing and landscape from [Host] and moves to what they say.
 *
 * Height: measured with AT_MOST (portrait) it takes what it needs. That is the grabber for CLOSED,
 * plus [Face.primary] for PEEK, plus [Face.more] up to [Face.moreHeight] for OPEN. Measured with
 * EXACTLY (landscape) it fills that height, and [Face.more] gets whatever the rest leaves. It never
 * gets more than it is given: then [Face.more] scrolls earlier.
 *
 * The bottom row stays where it is while the deck goes up. [Face.more] hangs under the grabber and
 * comes out from behind the bottom row, so what is under the finger moves with the finger.
 *
 * While [Host.typing] the grabber gives way to [editor], which names the computer and shows the word
 * being composed, with "Hide" next to it. Under that is the bottom row of the Keys face, whatever
 * [Host.face] is, and under that the phone keyboard.
 */
@SuppressLint("ViewConstructor")
class DeckView(private val host: Host, private val faces: Map<FaceId, Face>) : FrameLayout(host.context) {
    /**
     * Takes the text of the phone keyboard. MainActivity connects it, and opens and closes the keyboard
     * right after [refresh]. It is on the screen only while typing, because a hidden view cannot have a
     * keyboard.
     */
    val editor = RemoteKeyboardView(context)

    private val hide = KeyButton(context).apply {
        label = "Hide"
        spoken = "Hide the phone keyboard"
        textSize = Theme.TEXT_BODY
        paintedHeight = Theme.CHIP_HEIGHT
        onPress = host::stopTyping
    }
    private val grabber = DeckGrabber(context, Finger())
    private val more = ScrollView(context)
    private val primary = FrameLayout(context)

    private var face = faces.getValue(host.face)
    private var typing = false
    private var landscape = false

    private var head = 0
    private var heights = DeckHeights(0, 0)
    /** How much shows under the head, in pixels. */
    private var shown = 0
    /** How much will show once nothing moves any more. */
    private var goal = 0
    /** Set while a finger holds the deck. */
    private var pulled: Float? = null

    /** From 0 to 1 on the way from [leftFrom] to [goal]. */
    private var way = 1f
    private var leftFrom = 0
    /** The next layout may bring another height, and the deck should move there and not jump. */
    private var gently = false
    private val mover = ValueAnimator.ofFloat(0f, 1f).apply {
        duration = MOVE_MS
        interpolator = PathInterpolator(.2f, .8f, .2f, 1f)
        addUpdateListener { way = it.animatedValue as Float; requestLayout() }
    }
    private val setOff = Runnable { mover.start() }

    private val fill = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Theme.PANEL }
    private val line = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Theme.PANEL_LINE; style = Paint.Style.STROKE; strokeWidth = dp(1f) }
    private val surface = RectF()

    init {
        setWillNotDraw(false)
        // Selected keys have a ring that reaches out of them. drawChild does the clipping instead.
        clipChildren = false
        val side = px(Theme.SIDE)
        for (holder in listOf(more, primary)) {
            holder.clipChildren = false; holder.clipToPadding = false
            holder.setPadding(side, 0, side, px(Theme.GAP))
        }
        // The bottom row is in front, so that a touch never goes to a key that is still behind it.
        listOf(grabber, editor, hide, more, primary).forEach(::addView)
    }

    /** Something that [Host] knows has changed. */
    fun refresh() {
        val turned = landscape != host.landscape || typing != host.typing
        typing = host.typing; landscape = host.landscape
        face = faces.getValue(host.face)
        if (fill(more, face.more)) { more.scrollTo(0, 0); more.animate().cancel(); more.translationX = 0f }
        fill(primary, if (typing) faces.getValue(FaceId.KEYS).primary else face.primary)

        for (view in listOf(editor, hide)) view.visibility = if (typing) VISIBLE else GONE
        grabber.visibility = if (typing) GONE else VISIBLE
        if (typing) editor.title = "Typing on ${host.computers.current.ifEmpty { "the computer" }}"
        grabber.title = face.title
        grabber.titleOpens = host.editing
        grabber.pages = face.pageCount; grabber.page = face.page
        grabber.pullable = !landscape
        grabber.spokenHeight = if (landscape) "" else when (host.detent) {
            Detent.CLOSED -> "folded"; Detent.PEEK -> "one row"; Detent.OPEN -> "open"
        }

        // Turning the phone and the phone keyboard change everything around the deck as well.
        if (turned) { pulled = null; stop() }
        gently = !turned && isAttachedToWindow
        requestLayout()
    }

    /** True if [view] was not in there before. */
    private fun fill(holder: ViewGroup, view: View): Boolean {
        if (holder.getChildAt(0) === view) return false
        holder.removeAllViews()
        (view.parent as? ViewGroup)?.removeView(view)
        holder.addView(view, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT))
        return true
    }

    // ------------------------------------------------------------- height

    /** The faces other than Keys scroll, and a line shows where they go behind the bottom row. */
    private val lined get() = !typing && face.id != FaceId.KEYS
    /** Between [more] and [primary], apart from the gap at the end of [more]. */
    private val seam get() = if (lined) px(Theme.GAP) else 0

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val width = MeasureSpec.getSize(widthMeasureSpec)
        val limit = MeasureSpec.getSize(heightMeasureSpec)
        val filling = MeasureSpec.getMode(heightMeasureSpec) == MeasureSpec.EXACTLY
        fun exactly(size: Int) = MeasureSpec.makeMeasureSpec(size.coerceAtLeast(0), MeasureSpec.EXACTLY)
        fun upTo(size: Int) = MeasureSpec.makeMeasureSpec(size.coerceAtLeast(0), MeasureSpec.AT_MOST)

        if (typing) {
            editor.measure(exactly(width - px(HIDE_WIDTH) - px(Theme.SIDE)), upTo(limit))
            head = editor.measuredHeight
            hide.measure(exactly(px(HIDE_WIDTH)), exactly(head))
        } else {
            head = px(Theme.GRABBER_HEIGHT)
            grabber.measure(exactly(width), exactly(head))
        }
        primary.measure(exactly(width), MeasureSpec.makeMeasureSpec(0, MeasureSpec.UNSPECIFIED))
        heights = if (typing) DeckHeights(primary.measuredHeight, 0) else {
            val room = limit - head - primary.measuredHeight - seam
            more.measure(exactly(width), upTo(if (filling) room else minOf(room, px(face.moreHeight) + more.paddingBottom)))
            DeckHeights(primary.measuredHeight, more.measuredHeight + seam)
        }

        val rest = if (filling) limit - head else heights.of(if (typing) Detent.PEEK else host.detent)
        if (pulled == null) {
            if (gently && !filling && rest != (if (way < 1f) goal else shown) && width == measuredWidth) leave()
            gently = false
        }
        goal = rest
        shown = pulled?.let(heights::within)?.roundToInt() ?: (leftFrom + (rest - leftFrom) * way).roundToInt()
        setMeasuredDimension(width, if (filling) limit else (head + shown).coerceAtMost(limit))
    }

    /** Starts on the way from the height it has now. */
    private fun leave() {
        stop()
        leftFrom = shown; way = 0f
        postOnAnimation(setOff)
    }

    private fun stop() {
        removeCallbacks(setOff)
        mover.cancel()
        way = 1f
    }

    override fun onLayout(changed: Boolean, left: Int, top: Int, right: Int, bottom: Int) {
        val width = right - left; val height = bottom - top
        // Pushed out at the bottom when the deck is lower than its bottom row.
        val row = maxOf(head, height - heights.primary)
        primary.layout(0, row, width, row + heights.primary)
        primary.visibility = if (height > head) VISIBLE else INVISIBLE
        // What was not measured now is not placed either, or Android would think that it is up to date.
        if (typing) {
            editor.layout(0, 0, editor.measuredWidth, head)
            hide.layout(editor.measuredWidth, 0, editor.measuredWidth + hide.measuredWidth, head)
        } else {
            grabber.layout(0, 0, width, head)
            val start = if (landscape) row - seam - more.measuredHeight else head
            more.layout(0, start, width, start + more.measuredHeight)
        }
        more.visibility = if (!typing && height - head > heights.primary) VISIBLE else INVISIBLE
        invalidate()
    }

    override fun onDetachedFromWindow() { stop(); pulled = null; super.onDetachedFromWindow() }

    override fun onDraw(canvas: Canvas) {
        val radius = dp(Theme.RADIUS_DECK)
        val half = line.strokeWidth / 2
        canvas.save()
        canvas.clipRect(0, 0, width, height)
        // The lower corners are cut off.
        surface.set(half, half, width - half, height + 2 * radius)
        canvas.drawRoundRect(surface, radius, radius, fill)
        canvas.drawRoundRect(surface, radius, radius, line)
        if (lined && more.visibility == VISIBLE) { val y = primary.top - px(Theme.GAP).toFloat(); canvas.drawLine(0f, y, width.toFloat(), y, line) }
        canvas.restore()
    }

    override fun drawChild(canvas: Canvas, child: View, drawingTime: Long): Boolean {
        canvas.save()
        // The ring of a selected key needs half the gap on every side.
        val ring = dp(Theme.GAP) / 2
        if (child === more) canvas.clipRect(0f, head - ring, width.toFloat(), primary.top - if (lined) dp(Theme.GAP) else ring)
        else canvas.clipRect(0f, -ring, width.toFloat(), height.toFloat())
        return super.drawChild(canvas, child, drawingTime).also { canvas.restore() }
    }

    // -------------------------------------------------------- the grabber

    private inner class Finger : DeckGrabber.Moves {
        private var from = 0f

        override fun tapped(onTitle: Boolean) {
            if (onTitle && host.editing && face.onTitleTap()) return tick()
            if (landscape) return
            tick()
            host.setDetent(host.detent.tapped())
        }

        override fun pullStarted(): Boolean {
            if (typing || landscape) return false
            stop()
            from = shown.toFloat(); pulled = from
            return true
        }

        override fun pulled(down: Float) {
            val before = pulled ?: return
            val next = heights.within(from - down)
            if (next != before) { pulled = next; requestLayout() }
        }

        override fun letGo(speed: Float) {
            val height = pulled ?: return
            release(height)
            host.setDetent(heights.landing(host.detent, height, speed))
        }

        override fun pullLost() { release(pulled ?: return) }

        private fun release(height: Float) {
            pulled = null; shown = height.roundToInt(); leftFrom = shown
            gently = true
            requestLayout()
        }

        override fun slid(right: Float) { more.translationX = right * FOLLOW }

        override fun slideEnded(step: Int) {
            if (step != 0) {
                tick()
                face.turnPage(step)
                more.scrollTo(0, 0)
                // The next page comes in from the side that the finger went away from.
                more.translationX = step * dp(56f)
                if (!host.editing) host.hint(face.title)
                if (host.detent == Detent.CLOSED) host.setDetent(Detent.PEEK) else refresh()
            }
            more.animate().translationX(0f).setDuration(MOVE_MS).setInterpolator(mover.interpolator).start()
        }
    }

    private companion object {
        const val MOVE_MS = 220L
        const val HIDE_WIDTH = 84f
        /** The page goes along with the finger a little, to show that there is another one. */
        const val FOLLOW = .35f
    }
}
