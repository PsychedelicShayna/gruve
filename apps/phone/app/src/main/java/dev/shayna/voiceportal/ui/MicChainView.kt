package dev.shayna.voiceportal.ui

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import android.text.TextPaint
import android.view.View
import dev.shayna.voiceportal.ChainState
import dev.shayna.voiceportal.ChainStep
import dev.shayna.voiceportal.MicSnapshot
import kotlin.math.roundToInt

/**
 * The way of the sound in four steps, each with a light and with what it does right now, and the
 * numbers under it. It answers "is anything listening?" at a glance. A tap opens the details.
 */
@SuppressLint("ViewConstructor")
internal class MicChainView(context: Context, onTap: () -> Unit) : View(context) {
    private var steps: List<Pair<String, ChainStep>> = emptyList()
    private var stats = MicStats("", "", "")

    private val name = Theme.textPaint(context, Theme.TEXT_SMALL, Theme.INK, Theme.MEDIUM)
    private val state = Theme.textPaint(context, 10.5f, Theme.MUTED)
    private val number = Theme.textPaint(context, Theme.TEXT_SMALL, Theme.MUTED)
    private val link = Theme.textPaint(context, Theme.TEXT_SMALL, Theme.ON_TEXT, Theme.MEDIUM)
    private val light = Paint(Paint.ANTI_ALIAS_FLAG).apply { strokeWidth = dp(1.5f) }
    private val touched = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Theme.KEY }
    private val bounds = RectF()

    init { setOnClickListener { tick(); onTap() } }

    fun show(mic: MicSnapshot) {
        val nextSteps = listOf("Phone", "PC", "Virtual mic", "Reader").zip(mic.chain.steps)
        val nextStats = micStats(mic)
        if (nextSteps == steps && nextStats == stats) return
        steps = nextSteps; stats = nextStats
        contentDescription = (steps.map { (name, step) -> "$name: ${step.text}" } + listOf(stats.rate, stats.lost, stats.age, "Opens the details"))
            .filter(String::isNotEmpty).joinToString(". ")
        invalidate()
    }

    private val edge get() = dp(5f)
    private fun rows() = name.fontSpacing + state.fontSpacing + dp(7f) + 2 * number.fontSpacing

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) =
        setMeasuredDimension(MeasureSpec.getSize(widthMeasureSpec), (rows() + 2 * edge).roundToInt().coerceAtLeast(px(Theme.TOUCH)))

    override fun onDraw(canvas: Canvas) {
        if (isPressed) {
            bounds.set(0f, 0f, width.toFloat(), height.toFloat())
            canvas.drawRoundRect(bounds, dp(Theme.RADIUS_KEY), dp(Theme.RADIUS_KEY), touched)
        }
        val side = dp(4f)
        val names = edge + name.fontSpacing / 2
        val states = edge + name.fontSpacing + state.fontSpacing / 2
        val room = width - 2 * side
        var x = side
        val radius = dp(4f)
        steps.forEachIndexed { i, (title, step) ->
            val column = room * COLUMNS[i]
            val textX = x + 2 * radius + dp(5f)
            // Whatever has reached the next step has come through this line.
            if (i < 3) {
                val start = textX + name.measureText(title) + dp(5f)
                val end = x + column - dp(5f)
                light.style = Paint.Style.STROKE
                light.color = if (steps[i + 1].second.state in LIT) Theme.ON_LINE else Theme.UNLIT
                if (end > start) canvas.drawLine(start, names, end, names, light)
            }
            drawLight(canvas, x + radius, names, radius, step.state)
            name.color = if (step.state == ChainState.OFF || step.state == ChainState.UNKNOWN) Theme.MUTED else Theme.INK
            canvas.drawMiddle(title, textX, names, name)
            state.color = when (step.state) { ChainState.WARN -> Theme.GOLD; ChainState.FAILED -> Theme.RED_TEXT; else -> Theme.MUTED }
            canvas.drawMiddle(state.cut(step.text, column - dp(4f)), x, states, state)
            x += column
        }

        val first = edge + name.fontSpacing + state.fontSpacing + dp(7f) + number.fontSpacing / 2
        drawSides(canvas, side, first, stats.rate, stats.age, number)
        drawSides(canvas, side, first + number.fontSpacing, stats.lost, "Details ›", link)
    }

    private fun drawSides(canvas: Canvas, side: Float, y: Float, left: String, right: String, paint: TextPaint) {
        val rightWidth = paint.measureText(right)
        canvas.drawMiddle(right, width - side - rightWidth, y, paint)
        canvas.drawMiddle(number.cut(left, width - 2 * side - rightWidth - dp(10f)), side, y, number)
    }

    /** Full for a step that works or not, hollow for one that waits or that nobody has asked. */
    private fun drawLight(canvas: Canvas, x: Float, y: Float, radius: Float, state: ChainState) {
        val hollow = state == ChainState.WAITING || state == ChainState.UNKNOWN
        light.style = if (hollow) Paint.Style.STROKE else Paint.Style.FILL
        light.color = when (state) {
            ChainState.OFF, ChainState.UNKNOWN -> Theme.UNLIT
            ChainState.WAITING, ChainState.ON -> Theme.MINT
            ChainState.WARN -> Theme.GOLD
            ChainState.FAILED -> Theme.RED
        }
        canvas.drawCircle(x, y, if (hollow) radius - light.strokeWidth / 2 else radius, light)
    }

    override fun drawableStateChanged() { super.drawableStateChanged(); invalidate() }
    override fun getAccessibilityClassName(): CharSequence = "android.widget.Button"

    private companion object {
        val LIT = setOf(ChainState.ON, ChainState.WARN)
        /** The width of each step, so that the lines between names of such different length are all long enough to be seen. */
        val COLUMNS = floatArrayOf(.25f, .23f, .30f, .22f)
    }
}
