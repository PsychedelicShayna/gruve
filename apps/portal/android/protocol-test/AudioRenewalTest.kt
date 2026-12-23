import dev.shayna.voiceportal.PortalProtocol
import dev.shayna.voiceportal.SecureAudio
import dev.shayna.voiceportal.renewAudio
import java.io.ByteArrayInputStream
import java.io.DataInputStream
import java.io.EOFException
import java.io.IOException
import java.net.SocketException
import java.net.SocketTimeoutException
import java.nio.charset.CharacterCodingException
import java.security.cert.CertificateException
import javax.net.ssl.SSLException
import javax.net.ssl.SSLHandshakeException
import javax.net.ssl.SSLPeerUnverifiedException

fun main() {
    var now = 0L
    fun session() = SecureAudio(ByteArray(16), ByteArray(32), ByteArray(8), 600_000) { now * 1_000_000 }
    val packet = ByteArray(SecureAudio.HEADER + 2 + SecureAudio.TAG)
    val original = session()
    val waits = mutableListOf<Long>()
    var attempts = 0
    renewAudio(original, { attempts == 8 }, { waits.add(it); now += it }) {
        when (++attempts) {
            1, 2 -> {
                check(original.seal(packet, 2) == attempts - 1)
                throw SocketTimeoutException()
            }
            4 -> throw SSLHandshakeException("timeout").apply { initCause(SocketTimeoutException()) }
            5 -> throw SSLException("connection abort", SocketException("connection reset"))
            6 -> throw SSLHandshakeException("connection closed by peer")
            7 -> throw SSLHandshakeException("handshake aborted").apply { initCause(EOFException()) }
            else -> session()
        }
    }
    check(waits == listOf(476_000L, 1_000L, 2_000L, 476_000L, 1_000L, 2_000L, 4_000L, 8_000L))

    val expiring = session()
    waits.clear()
    val offline = IOException("offline")
    val expiry = runCatching {
        renewAudio(expiring, { false }, { waits.add(it); now += it }) { throw offline }
    }.exceptionOrNull()
    check(waits.take(7) == listOf(476_000L, 1_000L, 2_000L, 4_000L, 8_000L, 10_000L, 10_000L))
    check(waits.sum() == 595_000L && waits.last() == 4_000L)
    check(expiry is IllegalStateException && expiry.cause === offline && expiring.remainingMs() == 0L)
    check(runCatching { expiring.seal(packet, 2) }.isFailure)

    val badPin = SSLHandshakeException("identity").apply { initCause(CertificateException("pin mismatch")) }
    for (fatal in listOf(badPin, IOException(badPin), SSLPeerUnverifiedException("identity"), IllegalArgumentException("format"))) {
        var calls = 0
        val failure = runCatching {
            renewAudio(session(), { calls > 0 }, { now += it }) { calls++; throw fatal }
        }.exceptionOrNull()
        check(failure === fatal && calls == 1)
    }
    fun responseFailure(status: Byte, vararg body: Byte): Throwable? {
        val frame = "VPCR".toByteArray() + byteArrayOf(1, PortalProtocol.AUDIO.toByte(), status, 0, 0, 0, 0, 2, *body)
        var calls = 0
        return runCatching {
            renewAudio(session(), { calls > 0 }, { now += it }) {
                calls++
                PortalProtocol.reply(DataInputStream(ByteArrayInputStream(frame)), PortalProtocol.AUDIO)
                session()
            }
        }.exceptionOrNull()
    }
    check(responseFailure(2) is IllegalStateException) // Rejected, then EOF before the body.
    check(responseFailure(0, -64, -128) is CharacterCodingException)
    check(responseFailure(0) == null) // A lost success body is retryable.

    var stopped = false
    renewAudio(session(), { stopped }, { stopped = true }) { error("renewed after stop") }
    println("Audio renewal retries, reset, expiry, rejection and stop passed")
}
