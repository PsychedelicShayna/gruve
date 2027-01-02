package dev.shayna.voiceportal

import android.content.ClipboardManager
import android.content.Context
import android.os.Handler
import android.os.Looper
import android.widget.Toast

/**
 * Reads the phone clipboard and sends it to the daemon. The control channel is
 * a separate pinned-TLS connection to the audio base port; it never touches the
 * running Streamers.
 */
object ClipboardActions {
    const val PREFS = "settings"

    /** Android 10+ only lets the focused app read the clipboard, so call this while an Activity has focus. */
    fun readClipboard(context: Context): String? {
        val cm = context.getSystemService(ClipboardManager::class.java) ?: return null
        val clip = cm.primaryClip ?: return null
        if (clip.itemCount == 0) return null
        return clip.getItemAt(0).coerceToText(context)?.toString()
    }

    /**
     * Reads the clipboard now (main thread, focused) and sends it on a worker thread. The outcome goes
     * to [report] on the main thread, or becomes an Android toast when the caller has no screen of its own.
     */
    fun sendCurrent(context: Context, host: String, port: Int, token: String, method: Int, pin: String,
                    report: ((String) -> Unit)? = null) {
        val app = context.applicationContext
        val text = readClipboard(context)
        if (text.isNullOrEmpty()) {
            tell(app, app.getString(R.string.clipboard_empty), report)
            return
        }
        val frame = try {
            PinnedTls.normalizePin(pin)
            require(token.toByteArray(Charsets.UTF_8).size in 1..32) { "Token must be 1–32 UTF-8 bytes" }
            ClipboardFrame.encode(method, token, text)
        } catch (e: Exception) {
            tell(app, e.message ?: "Cannot send", report)
            return
        }
        Thread({
            val r = ClipboardSender.send(host, port, frame, pin)
            tell(app, r.message, report)
        }, "voiceportal-clipboard").start()
    }

    /** Uses the saved host, port, token, server pin and paste method. */
    fun sendWithSavedSettings(context: Context, report: ((String) -> Unit)? = null) {
        val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val host = prefs.getString("host", "")?.trim().orEmpty()
        if (host.isEmpty()) {
            tell(context.applicationContext, context.getString(R.string.clipboard_no_host), report)
            return
        }
        sendCurrent(
            context,
            host,
            prefs.getInt("port", 47225),
            prefs.getString("token", "") ?: "",
            prefs.getInt("paste_method", 0).coerceIn(ClipboardFrame.METHODS.indices),
            prefs.getString("server_pin", "") ?: "",
            report,
        )
    }

    private fun tell(app: Context, message: String, report: ((String) -> Unit)?) {
        Handler(Looper.getMainLooper()).post {
            if (report != null) report(message) else Toast.makeText(app, message, Toast.LENGTH_LONG).show()
        }
    }
}
