package dev.shayna.voiceportal

import java.io.IOException
import java.net.SocketTimeoutException
import javax.net.ssl.SSLException

/** The daemon keeps the active key valid until it sees a frame with the new one. */
internal fun renewAudio(
    initial: SecureAudio,
    closed: () -> Boolean,
    sleep: (Long) -> Unit = Thread::sleep,
    renew: () -> SecureAudio,
) {
    var active = initial
    var delay = active.remainingMs() * 4 / 5
    var retry = 1_000L
    while (!closed()) {
        sleep(delay)
        if (closed()) return
        check(active.remainingMs() > 0) { "Audio key expired during renewal" }
        try {
            active = renew()
            delay = active.remainingMs() * 4 / 5
            retry = 1_000L
        } catch (e: IOException) {
            // A timeout wrapped by PinnedTls during the handshake is transient.
            // Identity failures, malformed replies and explicit rejections are final.
            if (e is SSLException && e.cause !is SocketTimeoutException) throw e
            val left = active.remainingMs()
            if (left <= 0) throw e
            delay = minOf(retry, left)
            retry = minOf(retry * 2, 10_000L)
        }
    }
}
