// STUB: replaced by lane faces
package dev.shayna.voiceportal.ui

import android.annotation.SuppressLint
import android.view.Gravity
import android.widget.LinearLayout

/**
 * What a first start shows instead of the trackpad: how to pair, [Host.startPairing],
 * [MoreFace.editComputer] with null, and [Host.skipPairing]. It covers the whole window and hides by
 * itself as soon as a computer is saved. MainActivity sets its padding to keep clear of Android's bars,
 * so own margins go on the children.
 */
@SuppressLint("ViewConstructor")
class PairIntro(host: Host) : LinearLayout(host.context) {
    init {
        orientation = VERTICAL
        gravity = Gravity.CENTER
        setBackgroundColor(Theme.SHELL)
        // Touches between the controls must not reach the trackpad behind.
        isClickable = true
        fun button(name: String, look: Look, act: () -> Unit) = addView(KeyButton(context).apply { label = name; this.look = look; fireOnLift = true; onPress = act },
            LayoutParams(px(280f), px(Theme.TILE_HEIGHT)).apply { topMargin = px(Theme.GAP) })
        addView(words(context, "Run “gruve pair” on your PC, then scan the code it shows.", 16f, Theme.INK).apply { gravity = Gravity.CENTER })
        button("Scan the code", Look.PRIMARY) { host.startPairing() }
        button("Enter details by hand", Look.NORMAL) { MoreFace.editComputer(host, null) }
        button("Not now", Look.NORMAL) { host.skipPairing() }
    }
}
