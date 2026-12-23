package dev.shayna.voiceportal

import java.io.DataInputStream
import java.security.cert.CertificateException
import javax.net.ssl.SSLHandshakeException

/** JVM interoperability fixture. Only use the ephemeral local test listeners. */
fun main() {
    val port = readln().toInt()
    require(port in 1..65535 && port !in 47225..47230)
    val pin = readln()
    val token = decodeHex(readln(), 32).decodeToString(throwOnInvalidSequence = true)
    val host = "127.0.0.1"
    val wrong = (if (pin.startsWith('0')) "1" else "0") + pin.drop(1)
    try {
        PinnedTls.connect(host, port, wrong).use { error("Unexpected identity acceptance") }
    } catch (failure: SSLHandshakeException) {
        check(generateSequence<Throwable>(failure) { it.cause }.any {
            it is CertificateException && it.message == "Server identity pin mismatch"
        })
    }
    PinnedTls.connect(host, port, pin).use { socket ->
        PortalProtocol.send(socket.outputStream, PortalProtocol.HEALTH, token, PortalProtocol.health(0, null))
        val reply = PortalProtocol.reply(DataInputStream(socket.inputStream), PortalProtocol.HEALTH)
        check(reply.status == 0)
        print(reply.json) // The Go harness validates the same idle snapshot on both paths.
    }
}
