package dev.shayna.voiceportal.ui

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.text.TextPaint
import android.text.TextUtils
import android.util.TypedValue
import android.view.HapticFeedbackConstants
import android.view.View

/**
 * The one visual language of the app, the same as the GRUVE menu on the desktop
 * (apps/controls/theme.py). Colours, radii and sizes are written here and nowhere else.
 *
 * Sizes are in dp and text sizes in sp. [dp], [px] and [sp] turn them into pixels.
 */
object Theme {
    // Surfaces, from the back to the front.
    const val PAD = 0xFF0B0E13.toInt()
    const val SHELL = 0xFF141820.toInt()
    const val PANEL = 0xFF1D2532.toInt()
    const val PANEL_LINE = 0xFF303E52.toInt()
    const val KEY = 0xFF283444.toInt()
    const val KEY_LINE = 0xFF3A485B.toInt()
    const val KEY_PRESSED = 0xFF3A4D66.toInt()
    const val SHEET = 0xFF222C3B.toInt()
    const val SHEET_LINE = 0xFF45546A.toInt()
    /** Over everything behind a sheet. */
    const val SCRIM = 0xA605070A.toInt()

    // Text.
    const val INK = 0xFFEDEFF6.toInt()
    const val MUTED = 0xFFABB9CA.toInt()
    const val DIM = 0xFF788699.toInt()

    /** The main action, and whatever is live. */
    const val MINT = 0xFF82E6C1.toInt()
    const val ON_MINT = 0xFF112A25.toInt()
    /** The smaller text on mint. */
    const val ON_MINT_SOFT = 0xFF1D5446.toInt()

    /** Armed, selected chip, active. */
    const val ON_TEXT = 0xFF93EACC.toInt()
    const val ON_FILL = 0xFF1E3B3B.toInt()
    const val ON_LINE = 0xFF4B9682.toInt()

    /** Selection in edit mode, and focus. */
    const val SKY = 0xFFB8CAFF.toInt()
    const val SKY_HALO = 0x29B8CAFF

    /** Warning, muted. */
    const val GOLD = 0xFFFFDA80.toInt()
    const val GOLD_SOFT = 0xFFB9A166.toInt()
    const val GOLD_FILL = 0xFF3A3423.toInt()
    const val GOLD_LINE = 0xFF7D6A36.toInt()

    /** Danger, stopped. */
    const val RED = 0xFFFF9E97.toInt()
    const val RED_TEXT = 0xFFFFB1AB.toInt()
    const val RED_SOFT = 0xFFC98B88.toInt()
    const val RED_FILL = 0xFF392A34.toInt()
    const val RED_LINE = 0xFF734047.toInt()

    /** The bar on the grabber, page dots of other pages, and lights that are off. */
    const val UNLIT = 0xFF4A5A70.toInt()

    // Radii.
    /** For labels inside a picture. A thin bar becomes round with it. */
    const val RADIUS_SMALL = 3f
    const val RADIUS_KEY = 10f
    const val RADIUS_PAD = 12f
    const val RADIUS_DECK = 16f
    const val RADIUS_SHEET = 18f

    // Sizes.
    const val KEY_HEIGHT = 50f
    const val TILE_HEIGHT = 62f
    const val CHIP_HEIGHT = 36f
    const val GAP = 6f
    const val SIDE = 10f
    /** Nothing that can be touched is smaller. */
    const val TOUCH = 48f
    const val STATUS_HEIGHT = 28f
    const val GRABBER_HEIGHT = 36f
    const val RAIL_HEIGHT = 56f
    const val STRIP_WIDTH = 30f
    /** The right column in landscape. */
    const val COLUMN_WIDTH = 300f
    const val HOLD_MS = 500L

    // Text sizes.
    const val TEXT_KEY = 15f
    const val TEXT_PAD = 14f
    const val TEXT_BODY = 13f
    const val TEXT_CHIP = 12.5f
    const val TEXT_SMALL = 11.5f
    const val TEXT_TINY = 10f

    val SANS: Typeface = Typeface.create("sans-serif", Typeface.NORMAL)
    val MEDIUM: Typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
    /** For key codes, commands and pins only. */
    val MONO: Typeface = Typeface.MONOSPACE

    fun textPaint(context: Context, size: Float, color: Int = INK, typeface: Typeface = SANS) =
        TextPaint(Paint.ANTI_ALIAS_FLAG or Paint.SUBPIXEL_TEXT_FLAG).apply {
            textSize = context.sp(size); this.color = color; this.typeface = typeface
        }

    /** A filled round surface, as a background for views that are not drawn by [KeyPainter]. */
    fun surface(context: Context, fill: Int, line: Int = fill, radius: Float = RADIUS_KEY, lineWidth: Float = 1f) =
        GradientDrawable().apply {
            setColor(fill); cornerRadius = context.dp(radius); setStroke(context.px(lineWidth), line)
        }

    /** [amount] 0 is [from], 1 is [to]. */
    fun mix(from: Int, to: Int, amount: Float): Int {
        fun part(shift: Int): Int {
            val a = from ushr shift and 0xFF; val b = to ushr shift and 0xFF
            return (a + ((b - a) * amount).toInt()).coerceIn(0, 255) shl shift
        }
        return part(24) or part(16) or part(8) or part(0)
    }

    fun fade(color: Int, alpha: Float) = ((color ushr 24) * alpha).toInt().coerceIn(0, 255) shl 24 or (color and 0xFFFFFF)
}

fun Context.dp(value: Float): Float = value * resources.displayMetrics.density
fun Context.px(value: Float): Int = (dp(value) + .5f).toInt()
fun Context.sp(value: Float): Float = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_SP, value, resources.displayMetrics)
fun View.dp(value: Float): Float = context.dp(value)
fun View.px(value: Float): Int = context.px(value)
fun View.sp(value: Float): Float = context.sp(value)

/** The short tick of a key that went down. */
fun View.tick() { performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP) }

/** The stronger one, when holding did something: grab, edit mode, a hold that was long enough. */
fun View.thump() { performHapticFeedback(HapticFeedbackConstants.LONG_PRESS) }

/** Draws one line with its middle at [centerY]. */
fun Canvas.drawMiddle(text: String, x: Float, centerY: Float, paint: Paint) =
    drawText(text, x, centerY - (paint.ascent() + paint.descent()) / 2, paint)

fun TextPaint.cut(text: String, width: Float): String =
    TextUtils.ellipsize(text, this, width.coerceAtLeast(0f), TextUtils.TruncateAt.END).toString()

/** What a key means right now. Pressed, selected and disabled come on top of it, see [KeyPainter.draw]. */
enum class Look(internal val fill: Int, internal val line: Int, internal val text: Int, internal val soft: Int, internal val pressed: Int) {
    NORMAL(Theme.KEY, Theme.KEY_LINE, Theme.INK, Theme.DIM, Theme.KEY_PRESSED),
    /** The one thing this place is for. */
    PRIMARY(Theme.MINT, Theme.MINT, Theme.ON_MINT, Theme.ON_MINT_SOFT, Theme.mix(Theme.MINT, Theme.ON_MINT, .16f)),
    /** A modifier that waits for the next key. A chip that is on. The active one of several. */
    ARMED(Theme.ON_FILL, Theme.ON_LINE, Theme.ON_TEXT, Theme.mix(Theme.ON_FILL, Theme.ON_TEXT, .7f), Theme.mix(Theme.ON_FILL, Theme.ON_LINE, .4f)),
    /** A modifier that stays. */
    LOCKED(Theme.MINT, Theme.MINT, Theme.ON_MINT, Theme.ON_MINT_SOFT, Theme.mix(Theme.MINT, Theme.ON_MINT, .16f)),
    /** On, but silent. Works, but not as it should. */
    WARNING(Theme.GOLD_FILL, Theme.GOLD_LINE, Theme.GOLD, Theme.GOLD_SOFT, Theme.mix(Theme.GOLD_FILL, Theme.GOLD_LINE, .4f)),
    /** Stops, deletes. */
    DANGER(Theme.RED_FILL, Theme.RED_LINE, Theme.RED_TEXT, Theme.RED_SOFT, Theme.mix(Theme.RED_FILL, Theme.RED_LINE, .4f)),
}

enum class Shape(internal val radius: Float, internal val text: Float) {
    /** A key: its label in the middle, and a small word under it if there is one. */
    KEY(Theme.RADIUS_KEY, Theme.TEXT_KEY),
    /** A larger button with its label and a line under it, both from the left. */
    TILE(Theme.RADIUS_KEY, Theme.TEXT_KEY),
    /** A floating button on the trackpad. Lets the pad shine through while it is [Look.NORMAL]. */
    PAD(Theme.RADIUS_PAD, Theme.TEXT_PAD),
    /** Fully round. */
    CHIP(0f, Theme.TEXT_CHIP),
}

/**
 * Draws keys, tiles, chips and pad buttons in all their states. Views use it through [KeyButton]. The
 * trackpad draws many buttons in one view and calls [draw] itself. Keep one per view.
 */
class KeyPainter(private val context: Context) {
    private val fill = Paint(Paint.ANTI_ALIAS_FLAG)
    private val line = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE }
    private val label = Theme.textPaint(context, Theme.TEXT_KEY, typeface = Theme.MEDIUM)
    private val small = Theme.textPaint(context, Theme.TEXT_TINY)
    private val body = RectF()
    private val around = RectF()

    /**
     * [selected] draws the ring of edit mode, which reaches 3 dp out of [bounds]: the parent must not
     * clip its children. [macro] draws the three dots of a binding with several steps. [progress]
     * from 0 to 1 fills the key from the left while a hold is counting.
     */
    fun draw(
        canvas: Canvas, bounds: RectF, text: String, sub: String = "", look: Look = Look.NORMAL, shape: Shape = Shape.KEY,
        pressed: Boolean = false, selected: Boolean = false, enabled: Boolean = true, macro: Boolean = false, progress: Float = 0f,
        textSize: Float = shape.text,
    ) {
        if (bounds.isEmpty) return
        val alpha = if (enabled) 1f else .4f
        val hair = context.dp(1f)
        val radius = if (shape == Shape.CHIP) bounds.height() / 2 else context.dp(shape.radius)
        body.set(bounds)
        body.inset(hair / 2, hair / 2)

        if (selected) {
            around.set(bounds)
            around.inset(-context.dp(1.5f), -context.dp(1.5f))
            line.strokeWidth = context.dp(3f); line.color = Theme.SKY_HALO
            canvas.drawRoundRect(around, radius + context.dp(1.5f), radius + context.dp(1.5f), line)
        }
        val clear = if (shape == Shape.PAD && look == Look.NORMAL && !pressed) PAD_OPACITY else 1f
        fill.color = Theme.fade(if (pressed) look.pressed else look.fill, clear * alpha)
        canvas.drawRoundRect(body, radius, radius, fill)
        if (progress > 0f) {
            canvas.save()
            canvas.clipRect(body.left, body.top, body.left + body.width() * progress.coerceAtMost(1f), body.bottom)
            fill.color = Theme.fade(look.text, .28f * alpha)
            canvas.drawRoundRect(body, radius, radius, fill)
            canvas.restore()
        }
        line.strokeWidth = if (selected) context.dp(1.5f) else hair
        line.color = Theme.fade(if (selected) Theme.SKY else look.line, alpha)
        canvas.drawRoundRect(body, radius, radius, line)

        label.color = Theme.fade(if (shape == Shape.CHIP && look == Look.NORMAL) Theme.MUTED else look.text, alpha)
        small.color = Theme.fade(look.soft, alpha)
        if (shape == Shape.TILE) drawTile(canvas, bounds, text, sub, textSize) else drawCentered(canvas, bounds, text, sub, shape, textSize)
        if (macro) drawDots(canvas, bounds)
    }

    private fun drawTile(canvas: Canvas, bounds: RectF, text: String, sub: String, size: Float) {
        val left = bounds.left + context.dp(12f)
        val room = bounds.width() - context.dp(20f)
        label.textAlign = Paint.Align.LEFT; small.textAlign = Paint.Align.LEFT
        small.textSize = context.sp(Theme.TEXT_SMALL - .5f)
        fitted(text, room, size, twoLines = false) { lines ->
            if (sub.isEmpty()) return@fitted canvas.drawMiddle(lines[0], left, bounds.centerY(), label)
            canvas.drawMiddle(lines[0], left, bounds.centerY() - context.sp(8f), label)
            canvas.drawMiddle(small.cut(sub, room), left, bounds.centerY() + context.sp(10f), small)
        }
    }

    private fun drawCentered(canvas: Canvas, bounds: RectF, text: String, sub: String, shape: Shape, size: Float) {
        val room = bounds.width() - context.dp(if (shape == Shape.CHIP) 16f else 8f)
        val x = bounds.centerX()
        label.textAlign = Paint.Align.CENTER; small.textAlign = Paint.Align.CENTER
        small.textSize = context.sp(Theme.TEXT_TINY)
        fitted(text, room, size, twoLines = sub.isEmpty() && shape != Shape.CHIP) { lines ->
            when {
                sub.isNotEmpty() -> {
                    canvas.drawMiddle(lines[0], x, bounds.centerY() - context.sp(6f), label)
                    canvas.drawMiddle(small.cut(sub, room), x, bounds.centerY() + context.sp(9f), small)
                }
                lines.size == 1 -> canvas.drawMiddle(lines[0], x, bounds.centerY(), label)
                else -> {
                    val half = label.textSize * .56f
                    canvas.drawMiddle(lines[0], x, bounds.centerY() - half, label)
                    canvas.drawMiddle(lines[1], x, bounds.centerY() + half, label)
                }
            }
        }
    }

    private inline fun fitted(text: String, room: Float, size: Float, twoLines: Boolean, draw: (List<String>) -> Unit) {
        val largest = context.sp(size)
        label.textSize = largest
        // A space that must not break looks the same and is not one.
        val fit = fitLabel(if (twoLines) text else text.replace(' ', '\u00A0'), room, largest, context.sp(Theme.TEXT_TINY), label::measureText)
        label.textSize = fit.size
        draw(fit.lines)
    }

    private fun drawDots(canvas: Canvas, bounds: RectF) {
        fill.color = small.color
        for (i in 0..2) canvas.drawCircle(bounds.right - context.dp(8f + i * 4f), bounds.top + context.dp(8f), context.dp(1.3f), fill)
    }

    private companion object { const val PAD_OPACITY = .72f }
}
