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

    /** Reads the clipboard now (main thread, focused) and sends it on a worker thread; the outcome comes back as a toast. */
    fun sendCurrent(context: Context, host: String, port: Int, token: String, method: Int, pin: String) {
        val app = context.applicationContext
        val text = readClipboard(context)
        if (text.isNullOrEmpty()) {
            toast(app, app.getString(R.string.clipboard_empty))
            return
        }
        val frame = try {
            PinnedTls.normalizePin(pin)
            require(token.toByteArray(Charsets.UTF_8).size in 1..32) { "Token must be 1–32 UTF-8 bytes" }
            ClipboardFrame.encode(method, token, text)
        } catch (e: Exception) {
            toast(app, e.message ?: "Cannot send")
            return
        }
        Thread({
            val r = ClipboardSender.send(host, port, frame, pin)
            toast(app, r.message)
        }, "voiceportal-clipboard").start()
    }

    /** Uses the saved host, port, token, server pin and paste method. */
    fun sendWithSavedSettings(context: Context) {
        val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val host = prefs.getString("host", "")?.trim().orEmpty()
        if (host.isEmpty()) {
            toast(context.applicationContext, context.getString(R.string.clipboard_no_host))
            return
        }
        sendCurrent(
            context,
            host,
            prefs.getInt("port", 47225),
            prefs.getString("token", "") ?: "",
            prefs.getInt("paste_method", 0).coerceIn(ClipboardFrame.METHODS.indices),
            prefs.getString("server_pin", "") ?: "",
        )
    }

    private fun toast(app: Context, message: String) {
        Handler(Looper.getMainLooper()).post { Toast.makeText(app, message, Toast.LENGTH_LONG).show() }
    }
}
