package dev.shayna.voiceportal

import java.net.InetSocketAddress
import java.net.Socket
import java.net.SocketTimeoutException
import javax.net.ssl.SSLHandshakeException
import java.security.MessageDigest
import java.security.SecureRandom
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLPeerUnverifiedException
import javax.net.ssl.SSLSocket
import javax.net.ssl.TrustManager
import javax.net.ssl.X509TrustManager

/** The explicitly provisioned SPKI pin is the server identity, not DNS or TOFU. */
object PinnedTls {
    private var cachedPin = ""
    private var cachedContext: SSLContext? = null

    fun normalizePin(value: String): String {
        val pin = value.trim().removePrefix("sha256:").lowercase()
        if (pin.length != 64 || pin.any { it.digitToIntOrNull(16) == null })
            throw SSLPeerUnverifiedException("Set the verified 64-hex server pin; no plaintext or TOFU fallback")
        return pin
    }

    @Synchronized private fun context(value: String): SSLContext {
        val pin = normalizePin(value)
        if (pin == cachedPin) return cachedContext!!
        val expected = decodeHex(pin, 32)
        val trust = object : X509TrustManager {
            override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
            override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?) {
                throw CertificateException("Client certificates not used")
            }
            override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?) {
                val leaf = chain?.firstOrNull() ?: throw CertificateException("Missing server certificate")
                leaf.checkValidity()
                val actual = MessageDigest.getInstance("SHA-256").digest(leaf.publicKey.encoded)
                if (!MessageDigest.isEqual(expected, actual)) throw CertificateException("Server identity pin mismatch")
            }
        }
        val ctx = SSLContext.getInstance("TLS")
        ctx.init(null, arrayOf<TrustManager>(trust), SecureRandom())
        cachedPin = pin
        cachedContext = ctx
        return ctx
    }

    fun connect(host: String, port: Int, pin: String, connectTimeoutMs: Int = 3000,
                readTimeoutMs: Int = 4000, opened: (Socket) -> Unit = {}): SSLSocket {
        val socket = context(pin).socketFactory.createSocket() as SSLSocket
        try {
            socket.enabledProtocols = socket.supportedProtocols.filter { it == "TLSv1.3" || it == "TLSv1.2" }.toTypedArray()
            socket.enabledCipherSuites = socket.supportedCipherSuites.filter {
                it.startsWith("TLS_AES_") || it == "TLS_CHACHA20_POLY1305_SHA256" ||
                    it == "TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256" || it == "TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384"
            }.toTypedArray()
            socket.soTimeout = 4000
            socket.tcpNoDelay = true
            opened(socket)
            socket.connect(InetSocketAddress(host, port), connectTimeoutMs)
            try {
                socket.startHandshake() // No token/application bytes before pin verification.
            } catch (e: SocketTimeoutException) {
                throw SSLHandshakeException("Host reached; TLS handshake timed out").apply { initCause(e) }
            }
            socket.soTimeout = readTimeoutMs
            return socket
        } catch (e: Exception) {
            runCatching { socket.close() } // Preserve the original identity/handshake failure.
            throw e
        }
    }
}

fun decodeHex(value: String, bytes: Int): ByteArray {
    require(value.length == bytes * 2) { "Invalid encoded key length" }
    return ByteArray(bytes) { i ->
        val hi = value[i * 2].digitToIntOrNull(16) ?: error("Invalid hex encoding")
        val lo = value[i * 2 + 1].digitToIntOrNull(16) ?: error("Invalid hex encoding")
        ((hi shl 4) or lo).toByte()
    }
}
