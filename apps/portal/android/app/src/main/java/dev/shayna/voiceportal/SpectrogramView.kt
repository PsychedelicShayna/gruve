package dev.shayna.voiceportal

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Rect
import android.graphics.RectF
import android.os.SystemClock
import android.util.AttributeSet
import android.view.View

/**
 * Scrolling spectrogram of one capture source: time runs left to right with
 * "now" at the right edge, frequency is log-scaled bottom to top, and colour is
 * band power (see [Spectrogram]). Computes only while [watch]ed and attached.
 */
class SpectrogramView(context: Context, attrs: AttributeSet? = null) : View(context, attrs) {
    private val history = 60 * Spectrogram.COLUMNS_PER_SECOND
    private val rows = 128
    private val guard = Any()
    private var bitmap: Bitmap? = null
    private var column = 0
    private var source: Streamer? = null
    private var worker: Thread? = null

    /** Visible history in seconds, at most 60. */
    var seconds = 10
        set(value) { field = value.coerceIn(1, 60); invalidate() }
    /** Shown in the plot while idle, e.g. why nothing is drawn. */
    var idleText = ""
        set(value) { field = value; invalidate() }

    private val density = resources.displayMetrics.density
    private val axisLeft = 34 * density
    private val axisBottom = 16 * density
    private val text = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.rgb(170, 170, 170); textSize = 10 * resources.displayMetrics.scaledDensity }
    private val idle = Paint(text).apply { textAlign = Paint.Align.CENTER; textSize = 13 * resources.displayMetrics.scaledDensity }
    private val grid = Paint().apply { color = Color.argb(70, 255, 255, 255); strokeWidth = density }
    private val frame = Paint().apply { color = Color.rgb(90, 90, 90); style = Paint.Style.STROKE; strokeWidth = density }
    private val smooth = Paint(Paint.FILTER_BITMAP_FLAG)
    private val src = Rect()
    private val dst = RectF()
    private val plot = RectF()
    private val black = IntArray(rows) { Color.BLACK }

    /** Starts drawing [streamer]'s audio, or stops when null. Same streamer again is a no-op. */
    fun watch(streamer: Streamer?) {
        if (streamer === source) return
        stop()
        if (streamer == null) return
        val analysis = Spectrogram(rows)
        synchronized(guard) {
            bitmap = Bitmap.createBitmap(history, rows, Bitmap.Config.ARGB_8888).apply { eraseColor(Color.BLACK) }
            column = 0
        }
        source = streamer
        streamer.spectrum = analysis
        worker = Thread({ run(analysis) }, "voiceportal-spectrogram").also { it.start() }
    }

    val watching: Streamer? get() = source

    private fun run(analysis: Spectrogram) {
        val periodMs = 1000L / Spectrogram.COLUMNS_PER_SECOND
        val origin = SystemClock.elapsedRealtime()
        var tick = 0L
        while (!Thread.currentThread().isInterrupted) {
            // A column per period whatever arrives, so the time axis stays true;
            // a period with no new audio is drawn black.
            val colors = analysis.column() ?: black
            synchronized(guard) {
                bitmap?.setPixels(colors, 0, 1, column, 0, 1, rows)
                column = (column + 1) % history
            }
            postInvalidate()
            tick++
            val wait = origin + tick * periodMs - SystemClock.elapsedRealtime()
            try { Thread.sleep(wait.coerceAtLeast(1)) } catch (_: InterruptedException) { break }
        }
    }

    fun stop() {
        source?.spectrum = null
        source = null
        worker?.interrupt(); worker?.join(); worker = null
        synchronized(guard) { bitmap?.recycle(); bitmap = null }
        invalidate()
    }

    override fun onDetachedFromWindow() { stop(); super.onDetachedFromWindow() }

    override fun onDraw(canvas: Canvas) {
        canvas.drawColor(Color.BLACK)
        plot.set(axisLeft, 2 * density, width - 2 * density, height - axisBottom)
        synchronized(guard) {
            val b = bitmap
            if (b != null) {
                val count = (seconds * Spectrogram.COLUMNS_PER_SECOND).coerceAtMost(history)
                val start = (column - count + history) % history
                val first = minOf(count, history - start)
                src.set(start, 0, start + first, rows)
                dst.set(plot.left, plot.top, plot.left + plot.width() * first / count, plot.bottom)
                canvas.drawBitmap(b, src, dst, smooth)
                if (first < count) {
                    src.set(0, 0, count - first, rows)
                    dst.set(plot.left + plot.width() * first / count, plot.top, plot.right, plot.bottom)
                    canvas.drawBitmap(b, src, dst, smooth)
                }
            }
        }
        // Frequency axis: log grid lines with labels.
        for ((hz, label) in listOf(100.0 to "100", 300.0 to "300", 1000.0 to "1k", 3000.0 to "3k", 10000.0 to "10k")) {
            val y = plot.bottom - plot.height() * Spectrogram.fractionOf(hz).toFloat()
            canvas.drawLine(plot.left, y, plot.right, y, grid)
            canvas.drawText(label, 2 * density, y + text.textSize / 3, text)
        }
        canvas.drawText("Hz", 2 * density, plot.top + text.textSize, text)
        // Time axis: five ticks back from now.
        for (i in 0..4) {
            val x = plot.right - plot.width() * i / 4
            canvas.drawLine(x, plot.bottom, x, plot.bottom + 3 * density, frame)
            val label = if (i == 0) "now" else "-%ss".format(trim(seconds * i / 4.0))
            val w = text.measureText(label)
            canvas.drawText(label, (x - w / 2).coerceIn(plot.left, width - w), height - 3 * density, text)
        }
        canvas.drawRect(plot, frame)
        if (bitmap == null && idleText.isNotEmpty()) canvas.drawText(idleText, plot.centerX(), plot.centerY(), idle)
    }

    private fun trim(v: Double) = if (v == Math.floor(v)) v.toInt().toString() else "%.1f".format(v)
}
