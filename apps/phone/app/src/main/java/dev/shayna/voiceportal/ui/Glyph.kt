package dev.shayna.voiceportal.ui

import android.graphics.Canvas
import android.graphics.Paint

/** The icons of the tabs, drawn as lines on a square of 24 units. */
enum class Glyph(private val lines: Canvas.(Paint) -> Unit) {
    KEYS({ keyboard(3f, 18f, 7f, 11f, 15f, paint = it) }),
    VOICE({ paint ->
        for ((x, half) in listOf(4f to 2f, 8f to 5f, 12f to 8f, 16f to 4f, 20f to 1f)) drawLine(x, 12 - half, x, 12 + half, paint)
    }),
    MIC({
        drawRoundRect(9f, 3f, 15f, 14f, 3f, 3f, it)
        drawArc(5.5f, 4.5f, 18.5f, 17.5f, 180f, -180f, false, it)
        drawLine(12f, 17.5f, 12f, 21f, it)
    }),
    /** Three sliders. */
    MORE({ paint ->
        for ((y, knob) in listOf(7f to 9f, 12f to 15f, 17f to 8f)) {
            drawLine(5f, y, knob - 1.8f, y, paint); drawLine(knob + 1.8f, y, 19f, y, paint)
            drawCircle(knob, y, 1.8f, paint)
        }
    }),
    TYPE({ keyboard(2.5f, 19f, 6.5f, 10f, 13.5f, 17f, paint = it) });

    /** [size] is the side of the square, in pixels. The colour is that of [paint], and everything else about it is set here. */
    fun draw(canvas: Canvas, centerX: Float, centerY: Float, size: Float, paint: Paint) {
        paint.style = Paint.Style.STROKE
        paint.strokeWidth = 1.7f
        paint.strokeCap = Paint.Cap.ROUND
        canvas.save()
        canvas.translate(centerX - size / 2, centerY - size / 2)
        canvas.scale(size / 24, size / 24)
        canvas.lines(paint)
        canvas.restore()
    }
}

private fun Canvas.keyboard(left: Float, width: Float, vararg keys: Float, paint: Paint) {
    drawRoundRect(left, 6f, left + width, 18f, 2.5f, 2.5f, paint)
    for (x in keys) drawPoint(x, 10f, paint)
    drawLine(8f, 14f, 16f, 14f, paint)
}
