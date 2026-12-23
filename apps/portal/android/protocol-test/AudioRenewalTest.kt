import dev.shayna.voiceportal.SecureAudio
import dev.shayna.voiceportal.renewAudio
import java.io.IOException
import java.net.SocketTimeoutException
import javax.net.ssl.SSLHandshakeException

fun main() {
    var now = 0L
    fun session() = SecureAudio(ByteArray(16), ByteArray(32), ByteArray(8), 600_000) { now * 1_000_000 }
    val packet = ByteArray(SecureAudio.HEADER + 2 + SecureAudio.TAG)
    val original = session()
    val waits = mutableListOf<Long>()
    var attempts = 0
    renewAudio(original, { attempts == 5 }, { waits.add(it); now += it }) {
        when (++attempts) {
            1, 2 -> {
                check(original.seal(packet, 2) == attempts - 1)
                throw SocketTimeoutException()
            }
            4 -> throw SSLHandshakeException("timeout").apply { initCause(SocketTimeoutException()) }
            else -> session()
        }
    }
    check(waits == listOf(476_000L, 1_000L, 2_000L, 476_000L, 1_000L))

    val expiring = session()
    val expiry = runCatching {
        renewAudio(expiring, { false }, { now += it }) { throw IOException("offline") }
    }.exceptionOrNull()
    check(expiry is IllegalStateException && expiring.remainingMs() == 0L)
    check(runCatching { expiring.seal(packet, 2) }.isFailure)

    for (fatal in listOf(SSLHandshakeException("identity"), IllegalStateException("rejected"), IllegalArgumentException("format"))) {
        var calls = 0
        val failure = runCatching {
            renewAudio(session(), { calls > 0 }, { now += it }) { calls++; throw fatal }
        }.exceptionOrNull()
        check(failure === fatal && calls == 1)
    }
    var stopped = false
    renewAudio(session(), { stopped }, { stopped = true }) { error("renewed after stop") }
    println("Audio renewal retries, reset, expiry, rejection and stop passed")
}
