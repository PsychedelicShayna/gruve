package dev.shayna.voiceportal.ui

import android.annotation.SuppressLint
import android.content.Context
import android.widget.LinearLayout

/**
 * A few sentences on a surface of their own, under a heading. For the first run and for the scanner,
 * the two places that fill the screen.
 */
@SuppressLint("ViewConstructor")
class PairPanel(context: Context) : LinearLayout(context) {
    private val title = words(context, size = 20f, color = Theme.INK, medium = true)
    private val detail = words(context, size = 15f)

    init {
        orientation = VERTICAL
        background = Theme.surface(context, Theme.PANEL, Theme.PANEL_LINE, Theme.RADIUS_DECK)
        setPadding(px(16f), px(14f), px(16f), px(16f))
        // The scanner changes these while the user looks at the PC and not at the phone.
        accessibilityLiveRegion = ACCESSIBILITY_LIVE_REGION_POLITE
        addView(title)
        addView(detail, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT).apply { topMargin = px(6f) })
    }

    fun say(title: CharSequence, detail: CharSequence) { this.title.text = title; this.detail.text = detail }
}
