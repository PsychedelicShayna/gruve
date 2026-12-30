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

    private val small = Theme.textPaint(context, 9f, Theme.MUTED).apply { setShadowLayer(dp(2f), 0f, 0f, Theme.PAD) }
    private val large = Theme.textPaint(context, Theme.TEXT_CHIP, Theme.MUTED).apply {
        textAlign = Paint.Align.CENTER
        setShadowLayer(dp(3f), 0f, 0f, Theme.PAD)
    }
    private val grid = Paint().apply { color = Theme.fade(Theme.INK, .10f); strokeWidth = dp(1f) }
    /** Silence is black in the palette. This lifts it to the colour of the surface, and leaves the rest almost as it is. */
    private val picture = Paint(Paint.FILTER_BITMAP_FLAG).apply { colorFilter = LightingColorFilter(-1, Theme.PAD) }
    private val frame = Runnable(::invalidate)
    private val from = Rect()
    private val to = RectF()

    init {
        background = Theme.surface(context, Theme.PAD, Theme.PANEL_LINE, RADIUS)
        foreground = Theme.surface(context, 0, Theme.PANEL_LINE, RADIUS)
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
        if (caption.isNotEmpty()) {
            val text = small.cut(caption, width / 2f)
            canvas.drawMiddle(text, width - dp(8f) - small.measureText(text), line, small)
        }
        if (message.isNotEmpty()) canvas.drawMiddle(large.cut(message, width - dp(24f)), width / 2f, height / 2f, large)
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
            // Above its line, unless that is above the picture.
            val above = y - dp(2f)
            canvas.drawText(label, dp(8f), if (above > small.textSize + dp(2f)) above else y + small.textSize, small)
        }
        canvas.drawText("now", width - dp(8f) - small.measureText("now"), height - dp(5f), small)
    }

    private companion object {
        const val RADIUS = 8f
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
