package dev.shayna.voiceportal

import java.io.DataInputStream
import java.io.IOException
import java.net.Socket
import org.json.JSONObject

/** Renew away from AudioRecord's loop, switch keys only at a frame boundary. */
class AudioKeys(private val host: String, private val port: Int, private val token: String, private val pin: String) {
    @Volatile var current: SecureAudio? = null
        private set
    @Volatile var failure: String? = null
        private set
    @Volatile private var closed = false
    @Volatile private var socket: Socket? = null
    private var worker: Thread? = null

    private fun renew(): Long {
        val grant = PinnedTls.connect(host, port, pin, opened = {
            socket = it
            if (closed) throw IOException("Audio stopped")
        }).use { s ->
            PortalProtocol.send(s.getOutputStream(), PortalProtocol.AUDIO, token)
            val reply = PortalProtocol.reply(DataInputStream(s.getInputStream()), PortalProtocol.AUDIO)
            check(reply.status == 0) { "Audio key request rejected (${reply.status})" }
            JSONObject(reply.json)
        }
        socket = null
        require(grant.getInt("rate") == 48000 && grant.getInt("channels") == 1 && grant.getInt("max_pcm") == SecureAudio.MAX_PCM) {
            "Daemon audio format is not 48 kHz mono"
        }
        val life = grant.getLong("expires_in_ms")
        val key = decodeHex(grant.getString("key"), 32)
        val next = try {
            SecureAudio(decodeHex(grant.getString("session_id"), 16), key,
                decodeHex(grant.getString("nonce_prefix"), 8), life)
        } finally { key.fill(0) }
        if (closed) throw IOException("Audio stopped")
        current = next
        return (life - 5000) * 4 / 5
    }

    fun start() {
        val firstDelay = renew()
        worker = Thread({
            try {
                var delay = firstDelay
                while (!closed) {
                    Thread.sleep(delay)
                    if (!closed) delay = renew()
                }
            } catch (e: Exception) {
                if (!closed) {
                    failure = "Encrypted audio renewal failed: ${e.message}; restart streaming"
                    current = null
                }
            }
        }, "voiceportal-audio-keys").also { it.start() }
    }

    fun close() {
        closed = true
        current = null
        runCatching { socket?.close() }
        worker?.interrupt()
    }
}
