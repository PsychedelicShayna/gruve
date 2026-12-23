package dev.shayna.voiceportal

import android.app.Activity

/**
 * Target of the notification's "Paste to PC" action. A service cannot read the
 * clipboard on Android 10+, so the action opens this invisible activity, which
 * reads it as soon as it has focus, hands the send to a worker thread and
 * finishes at once; the screen is not blocked while the PC answers.
 */
class ClipboardSendActivity : Activity() {
    private var handled = false

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (!hasFocus || handled) return
        handled = true
        ClipboardActions.sendWithSavedSettings(this)
        finish()
    }
}
