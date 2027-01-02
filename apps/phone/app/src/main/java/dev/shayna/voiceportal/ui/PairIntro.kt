package dev.shayna.voiceportal.ui

import android.annotation.SuppressLint
import android.content.res.Configuration
import android.text.SpannableStringBuilder
import android.text.Spanned
import android.text.style.ForegroundColorSpan
import android.text.style.TypefaceSpan
import android.view.Gravity
import android.view.ViewGroup
import android.widget.LinearLayout
import android.widget.ScrollView

/**
 * What a first start shows instead of the trackpad: what the app is for and how to connect it. The ways
 * on are at the bottom, next to the thumb, and the usual one is the lowest.
 *
 * It covers the whole window, and goes by itself as soon as a computer is saved. MainActivity sets its
 * padding to keep clear of Android's bars, so own margins are on the children.
 */
@SuppressLint("ViewConstructor")
class PairIntro(host: Host) : LinearLayout(host.context) {
    private val text = ScrollView(context)
    private val buttons = LinearLayout(context)

    init {
        setBackgroundColor(Theme.SHELL)
        // Touches between the controls must not reach the trackpad behind.
        isClickable = true

        val words = LinearLayout(context).apply {
            orientation = VERTICAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(px(SIDE), px(16f), px(SIDE), px(16f))
            addView(words(context, "Connect your PC", 26f, Theme.INK, medium = true))
            addView(words(context, "This phone then becomes its microphone, trackpad and keyboard.", 16f).apply { setPadding(0, px(8f), 0, px(20f)) })
            addView(PairPanel(context).apply {
                say("On your PC, run", SpannableStringBuilder().apply {
                    val command = length
                    append("gruve pair")
                    setSpan(TypefaceSpan("monospace"), command, length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
                    setSpan(ForegroundColorSpan(Theme.MINT), command, length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
                    append("\nIt shows a code that is valid for 90 seconds. Only scan a code that you made yourself on a PC you trust.")
                })
            })
        }
        // On a low screen, or with large text, the words scroll and the buttons stay.
        text.isFillViewport = true
        text.isVerticalScrollBarEnabled = false
        text.addView(words, ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT))
        buttons.orientation = VERTICAL
        fun button(name: String, look: Look, height: Float, act: () -> Unit) =
            buttons.addView(KeyButton(context).apply { label = name; this.look = look; fireOnLift = true; onPress = act },
                LayoutParams(LayoutParams.MATCH_PARENT, px(height)).apply { setMargins(px(SIDE), 0, px(SIDE), px(10f)) })
        button("Not now", Look.NORMAL, Theme.KEY_HEIGHT) { host.skipPairing() }
        button("Enter details by hand", Look.NORMAL, Theme.KEY_HEIGHT) { MoreFace.editComputer(host, null) }
        button("Scan the code", Look.PRIMARY, Theme.TILE_HEIGHT) { host.startPairing() }
        addView(text)
        addView(buttons)
        arrange(resources.configuration)
    }

    /** Below each other, or in landscape side by side: three buttons would leave no height for the words there. */
    private fun arrange(screen: Configuration) {
        val wide = screen.orientation == Configuration.ORIENTATION_LANDSCAPE
        orientation = if (wide) HORIZONTAL else VERTICAL
        gravity = Gravity.CENTER
        text.layoutParams = if (wide) LayoutParams(0, LayoutParams.MATCH_PARENT, 1f) else LayoutParams(LayoutParams.MATCH_PARENT, 0, 1f)
        buttons.layoutParams = if (wide) LayoutParams(0, LayoutParams.WRAP_CONTENT, 1f) else LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT)
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        arrange(newConfig)
    }

    private companion object { const val SIDE = 20f }
}
