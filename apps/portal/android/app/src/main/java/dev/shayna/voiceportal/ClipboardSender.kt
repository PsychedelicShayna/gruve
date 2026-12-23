package dev.shayna.voiceportal

import java.io.IOException
import java.net.ConnectException
import java.net.SocketTimeoutException

/** Sends one clipboard frame over pinned TLS. Blocking; call off the main thread. */
object ClipboardSender {
    class Result(val status: Int, val message: String) {
        val ok get() = status == ClipboardFrame.OK
    }

    /** Pseudo status for "never got a reply"; not a daemon status. */
    const val NO_REPLY = -1

    fun send(
        host: String,
        port: Int,
        frame: ByteArray,
        pin: String,
        connectTimeoutMs: Int = 3000,
        readTimeoutMs: Int = 40000, // the daemon may type for up to 30 s
    ): Result {
        var transmissionStarted = false
        try {
            PinnedTls.connect(host, port, pin, connectTimeoutMs, readTimeoutMs).use { s ->
                transmissionStarted = true
                s.getOutputStream().apply { write(frame); flush() }
                val status = s.getInputStream().read()
                if (status < 0) return Result(NO_REPLY, "Outcome unknown: PC closed before acknowledgement. Check PC; no automatic resend.")
                return Result(status, ClipboardFrame.statusText(status))
            }
        } catch (e: ConnectException) {
            return Result(NO_REPLY, "PC refused the connection; check address, control listener and firewall")
        } catch (e: SocketTimeoutException) {
            return Result(NO_REPLY, if (transmissionStarted) "Outcome unknown: acknowledgement timed out. Check PC; no automatic resend." else "Connection timed out; check address, VPN/route, firewall and daemon")
        } catch (e: IOException) {
            return Result(NO_REPLY, if (transmissionStarted) "Outcome unknown: ${e.message}. Check PC; no automatic resend." else "Connection failed: ${e.message}")
        }
    }
}
