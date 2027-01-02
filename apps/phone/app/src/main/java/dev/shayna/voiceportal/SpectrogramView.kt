package dev.shayna.voiceportal

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.LightingColorFilter
import android.graphics.Paint
import android.graphics.Rect
import android.graphics.RectF
import android.os.SystemClock
import android.text.TextPaint
import android.view.View
import dev.shayna.voiceportal.ui.Theme
import dev.shayna.voiceportal.ui.cut
import dev.shayna.voiceportal.ui.dp
import dev.shayna.voiceportal.ui.drawMiddle

/**
 * What one capture source heard: time runs from left to right with "now" at the right edge, frequency
 * is log-scaled from bottom to top, and the colour is the power of the band (see [Spectrogram]).
 *
 * The history belongs to the capture service and not to this view. So the picture is full as soon as
 * it shows up, however long nobody looked. A small view has no room for axes, so the few words that
 * explain it lie inside.
 */
@SuppressLint("ViewConstructor")
class SpectrogramView(context: Context) : View(context) {
    private var source: Streamer? = null

    /** Visible history in seconds, at most 60. */
    var seconds = 10
        set(value) { field = value.coerceIn(1, 60); invalidate() }
    /** In the upper right corner: what the picture shows. */
    var caption = ""
        set(value) { if (field != value) { field = value; invalidate() } }
    /** In the middle: why there is no picture, or why it is dark. */
    var message = ""
        set(value) { if (field != value) { field = value; invalidate() } }

    private val small = Theme.textPaint(context, 9f, Theme.MUTED)
    private val large = Theme.textPaint(context, Theme.TEXT_CHIP, Theme.MUTED)
    /** Under every word. Loud sound is as bright as the text. */
    private val plate = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Theme.fade(Theme.PAD, .7f) }
    private val grid = Paint().apply { color = Theme.fade(Theme.INK, .10f); strokeWidth = dp(1f) }
    /** Silence is black in the palette. This lifts it to the colour of the surface, and leaves the rest almost as it is. */
    private val picture = Paint(Paint.FILTER_BITMAP_FLAG).apply { colorFilter = LightingColorFilter(-1, Theme.PAD) }
    private val frame = Runnable(::invalidate)
    private val from = Rect()
    private val to = RectF()

    init {
        background = Theme.surface(context, Theme.PAD, Theme.PANEL_LINE, Theme.RADIUS_KEY)
        foreground = Theme.surface(context, 0, Theme.PANEL_LINE, Theme.RADIUS_KEY)
        clipToOutline = true
    }

    /** Draws what [streamer] hears from now on, with its history. Null stops drawing. */
    fun watch(streamer: Streamer?) {
        if (streamer === source) return
        source = streamer
        invalidate()
    }

    override fun onDraw(canvas: Canvas) {
        source?.let {
            drawHistory(canvas, it.history)
            drawScale(canvas)
            // Only ever one, or every change of the caption would add another stream of frames.
            removeCallbacks(frame)
            postDelayed(frame, FRAME_MS)
        }
        val line = small.fontSpacing / 2 + dp(4f)
        if (caption.isNotEmpty()) small.cut(caption, width / 2f).let { drawWords(canvas, it, width - dp(8f) - small.measureText(it), line, small) }
        if (message.isNotEmpty()) large.cut(message, width - dp(24f)).let { drawWords(canvas, it, (width - large.measureText(it)) / 2, height / 2f, large) }
    }

    /** Around the height [middle], on a plate if there is a picture behind. */
    private fun drawWords(canvas: Canvas, text: String, left: Float, middle: Float, paint: TextPaint) {
        if (source != null) {
            val half = paint.fontSpacing / 2
            to.set(left - dp(3f), middle - half, left + paint.measureText(text) + dp(3f), middle + half)
            canvas.drawRoundRect(to, dp(Theme.RADIUS_SMALL), dp(Theme.RADIUS_SMALL), plate)
        }
        canvas.drawMiddle(text, left, middle, paint)
    }

    private fun drawHistory(canvas: Canvas, history: SpectrumHistory) = synchronized(history) {
        val columns = history.bitmap.width
        val count = (seconds * Spectrogram.COLUMNS_PER_SECOND).coerceAtMost(columns)
        val start = (history.column - count + columns) % columns
        // The bitmap is a ring, so what is shown can lie in two pieces.
        val first = minOf(count, columns - start)
        val seam = width.toFloat() * first / count
        from.set(start, 0, start + first, history.bitmap.height)
        to.set(0f, 0f, seam, height.toFloat())
        canvas.drawBitmap(history.bitmap, from, to, picture)
        if (first < count) {
            from.set(0, 0, count - first, history.bitmap.height)
            to.set(seam, 0f, width.toFloat(), height.toFloat())
            canvas.drawBitmap(history.bitmap, from, to, picture)
        }
    }

    private fun drawScale(canvas: Canvas) {
        for ((hz, label) in FREQUENCIES) {
            val y = height * (1 - Spectrogram.fractionOf(hz).toFloat())
            canvas.drawLine(0f, y, width.toFloat(), y, grid)
            // On its line, unless a part of it would be outside the picture.
            val half = small.fontSpacing / 2 + dp(2f)
            drawWords(canvas, label, dp(8f), y.coerceIn(half, height - half), small)
        }
        drawWords(canvas, "now", width - dp(8f) - small.measureText("now"), height - small.fontSpacing / 2 - dp(4f), small)
    }

    private companion object {
        const val FRAME_MS = 50L
        val FREQUENCIES = listOf(100.0 to "100 Hz", 1_000.0 to "1 kHz", 10_000.0 to "10 kHz")
    }
}

/** Only spectrum colours survive the analysis window. No recording is retained. */
internal class SpectrumHistory {
    val analysis = Spectrogram(128)
    val bitmap = Bitmap.createBitmap(60 * Spectrogram.COLUMNS_PER_SECOND, 128, Bitmap.Config.ARGB_8888)
    var column = 0
        private set
    private val silence = IntArray(128) { Spectrogram.PALETTE[0] }
    private val worker = Thread({
        val interval = 1000L / Spectrogram.COLUMNS_PER_SECOND
        var due = SystemClock.elapsedRealtime()
        while (!Thread.currentThread().isInterrupted) {
            val colors = analysis.column() ?: silence
            synchronized(this) {
                bitmap.setPixels(colors, 0, 1, column, 0, 1, 128)
                column = (column + 1) % bitmap.width
            }
            due += interval
            try { Thread.sleep((due - SystemClock.elapsedRealtime()).coerceAtLeast(1)) }
            catch (_: InterruptedException) { break }
        }
    }, "gruve-spectrum")
    fun start() = worker.start()
    fun stop() = worker.interrupt()
}
