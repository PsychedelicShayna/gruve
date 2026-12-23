package dev.shayna.voiceportal

import java.io.IOException
import java.nio.charset.CharacterCodingException
import java.security.cert.CertificateException
import javax.net.ssl.SSLPeerUnverifiedException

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
    var lastFailure: IOException? = null
    while (!closed()) {
        sleep(delay)
        if (closed()) return
        if (active.remainingMs() == 0L) throw IllegalStateException("Audio key expired during renewal", lastFailure)
        try {
            active = renew()
            lastFailure = null
            delay = active.remainingMs() * 4 / 5
            retry = 1_000L
        } catch (e: IOException) {
            // TLS providers also wrap ordinary socket drops in SSLException.
            // A failed identity check or a fully received invalid reply is final.
            val terminal = generateSequence<Throwable>(e) { it.cause }.any {
                it is CertificateException || it is SSLPeerUnverifiedException || it is CharacterCodingException
            }
            if (terminal) throw e
            lastFailure = e
            val left = active.remainingMs()
            if (left <= 0) throw e
            delay = minOf(retry, left)
            retry = minOf(retry * 2, 10_000L)
        }
    }
}
