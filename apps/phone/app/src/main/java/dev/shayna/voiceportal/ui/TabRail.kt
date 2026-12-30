package dev.shayna.voiceportal.ui

import android.annotation.SuppressLint
import android.graphics.Canvas
import android.graphics.Paint
import android.view.MotionEvent
import android.view.View
import android.view.accessibility.AccessibilityNodeInfo
import android.widget.LinearLayout
import dev.shayna.voiceportal.Detent
import dev.shayna.voiceportal.FaceId

/**
 * The bottom line: the four faces, and Type at the right end. [onTab] and [onType] are called on
 * touch-down. Tapping the active tab folds the deck or pulls it up again, so that never needs a drag.
 */
@SuppressLint("ViewConstructor")
class TabRail(private val host: Host, onTab: (FaceId) -> Unit, onType: () -> Unit) : LinearLayout(host.context) {
    private val tabs = mapOf(
        FaceId.KEYS to Tab(Glyph.KEYS, "Keys") { onTab(FaceId.KEYS) },
        FaceId.VOICE to Tab(Glyph.VOICE, "Voice") { onTab(FaceId.VOICE) },
        FaceId.MIC to Tab(Glyph.MIC, "Mic") { onTab(FaceId.MIC) },
        FaceId.MORE to Tab(Glyph.MORE, "More") { onTab(FaceId.MORE) },
    )
    private val edge = Paint().apply { color = Theme.PANEL_LINE }

    init {
        setBackgroundColor(Theme.PANEL)
        tabs.values.forEach { addView(it, LayoutParams(0, LayoutParams.MATCH_PARENT, 1f)) }
        addView(Tab(Glyph.TYPE, "Type") { onType() }.apply { apart = true }, LayoutParams(px(62f), LayoutParams.MATCH_PARENT))
        refresh()
    }

    fun refresh() {
        for ((id, tab) in tabs) {
            tab.active = id == host.face
            tab.folded = host.detent == Detent.CLOSED
            tab.isSelected = tab.active
        }
        tabs.getValue(FaceId.MIC).light = micLight(host.mic.snapshot)
        // The warning itself is in About.
        tabs.getValue(FaceId.MORE).light = if (host.legacyApp) Theme.GOLD else 0
        tabs.values.forEach(View::invalidate)
    }

    override fun dispatchDraw(canvas: Canvas) {
        super.dispatchDraw(canvas)
        canvas.drawRect(0f, 0f, width.toFloat(), dp(1f), edge)
    }

    @SuppressLint("ClickableViewAccessibility")
    private inner class Tab(private val glyph: Glyph, private val name: String, private val tap: () -> Unit) : View(host.context) {
        var active = false
        var folded = false
        /** Set off from the tabs by a line, because it is not one. */
        var apart = false
        /** 0 for none. */
        var light = 0
        private val icon = Paint(Paint.ANTI_ALIAS_FLAG)
        private val dot = Paint(Paint.ANTI_ALIAS_FLAG)
        private val label = Theme.textPaint(context, 11f).apply { textAlign = Paint.Align.CENTER }

        init { contentDescription = name; isClickable = true }

        override fun onDraw(canvas: Canvas) {
            val x = width / 2f
            val color = when { isPressed -> Theme.INK; !active -> Theme.DIM; folded -> Theme.MUTED; else -> Theme.MINT }
            icon.color = color; label.color = color
            glyph.draw(canvas, x, height / 2f - dp(8f), dp(21f), icon)
            canvas.drawMiddle(name, x, height / 2f + dp(13f), label)
            if (light != 0) { dot.color = light; canvas.drawCircle(x + dp(13.5f), height / 2f - dp(15.5f), dp(3.5f), dot) }
            if (apart) canvas.drawRect(0f, 0f, dp(1f), height.toFloat(), edge)
        }

        override fun onTouchEvent(event: MotionEvent): Boolean {
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> { isPressed = true; tick(); tap() }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> isPressed = false
            }
            return true
        }
        override fun drawableStateChanged() { super.drawableStateChanged(); invalidate() }
        override fun performClick(): Boolean { super.performClick(); tap(); return true }
        override fun getAccessibilityClassName(): CharSequence = "android.widget.Button"
        override fun onInitializeAccessibilityNodeInfo(info: AccessibilityNodeInfo) {
            super.onInitializeAccessibilityNodeInfo(info)
            info.isSelected = active
        }
    }
}
