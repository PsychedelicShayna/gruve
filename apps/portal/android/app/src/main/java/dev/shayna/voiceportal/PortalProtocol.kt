package dev.shayna.voiceportal

import java.io.DataInputStream
import java.io.OutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.CharBuffer
import java.nio.charset.CodingErrorAction

/** VPCT/VPCR v1, shared by health and the separately authenticated input socket. */
object PortalProtocol {
    const val HEALTH = 1
    const val AUDIO = 2
    const val OPEN = 16
    const val MOVE = 17
    const val BUTTON = 18
    const val KEY = 19
    const val HEARTBEAT = 20
    const val CLOSE = 21
    const val TEXT = 22
    const val ACTION = 23
    const val MAX_TEXT = 1 shl 20
    const val MAX_ACTION_NAME = 64
    private val actionName = Regex("[A-Za-z0-9_-]{1,64}")
    data class Reply(val status: Int, val json: String)

    fun frame(op: Int, token: String, data: ByteArray = byteArrayOf()): ByteArray {
        if (op == TEXT || op == ACTION) {
            require(data.size <= if (op == TEXT) MAX_TEXT else MAX_ACTION_NAME) { "Input body too large" }
            val decoded = try {
                Charsets.UTF_8.newDecoder().onMalformedInput(CodingErrorAction.REPORT).onUnmappableCharacter(CodingErrorAction.REPORT).decode(ByteBuffer.wrap(data)).toString()
            } catch (_: java.nio.charset.CharacterCodingException) {
                throw IllegalArgumentException("Invalid UTF-8 input")
            }
            require('\u0000' !in decoded && (op != ACTION || actionName.matches(decoded))) { "Invalid input body" }
        } else {
            val want = when (op) { HEALTH -> 8; MOVE, KEY -> 4; BUTTON -> 2; AUDIO, OPEN, HEARTBEAT, CLOSE -> 0; else -> throw IllegalArgumentException("Unknown operation") }
            require(data.size == want) { "Invalid operation length" }
        }
        val secret = token.toByteArray(Charsets.UTF_8)
        require(secret.isNotEmpty() && secret.size <= 32) { "Token needs 1–32 UTF-8 bytes" }
        return ByteArray(44 + data.size).also { bytes ->
            val b = ByteBuffer.wrap(bytes).order(ByteOrder.BIG_ENDIAN)
            b.put("VPCT".toByteArray(Charsets.US_ASCII)); b.put(1); b.put(op.toByte()); b.putShort(0)
            b.putInt(data.size); b.put(secret); b.position(44); b.put(data)
        }
    }
    fun reply(input: DataInputStream, op: Int): Reply {
        val h = ByteArray(12); input.readFully(h)
        require(String(h, 0, 4, Charsets.US_ASCII) == "VPCR" && h[4].toInt() == 1 && (h[5].toInt() and 255) == op && h[7].toInt() == 0) { "Port reachable; invalid VoicePortal response" }
        val n = ByteBuffer.wrap(h).order(ByteOrder.BIG_ENDIAN).getInt(8)
        require(n in 2..16384) { "Invalid reply length" }
        val status = h[6].toInt() and 255
        // A grant uses a dedicated connection. Its rejection is final even if
        // the diagnostic body never arrives. Shared input sockets still drain it.
        if (op == AUDIO) check(status == 0) { "Audio key request rejected ($status)" }
        val body = ByteArray(n); input.readFully(body)
        val decoder = Charsets.UTF_8.newDecoder().onMalformedInput(CodingErrorAction.REPORT).onUnmappableCharacter(CodingErrorAction.REPORT)
        return Reply(status, decoder.decode(ByteBuffer.wrap(body)).toString())
    }
    fun send(output: OutputStream, op: Int, token: String, data: ByteArray = byteArrayOf()) {
        output.write(frame(op, token, data)); output.flush()
    }
    fun health(port: Int, sequence: Int?, levels: Boolean = true): ByteArray = ByteBuffer.allocate(8).order(ByteOrder.BIG_ENDIAN).apply {
        putShort(port.toShort()); put(((if (sequence != null) 1 else 0) or (if (levels) 2 else 0)).toByte()); put(0); putInt(sequence ?: 0)
    }.array()
    fun move(x: Int, y: Int): ByteArray = ByteBuffer.allocate(4).order(ByteOrder.BIG_ENDIAN).putShort(x.coerceIn(-2048,2048).toShort()).putShort(y.coerceIn(-2048,2048).toShort()).array()
    fun chord(key: Int, modifiers: Int, action: Int = 0): ByteArray {
        require(key in 1..KeyCatalog.maxId) { "Invalid key identifier" }
        require(modifiers in 0..15 && action in 0..2) { "Invalid key modifiers or action" }
        return byteArrayOf((key shr 8).toByte(), key.toByte(), modifiers.toByte(), action.toByte())
    }
    fun text(text: String): ByteArray {
        require(text.length <= MAX_TEXT) { "Input text too large" }
        require('\u0000' !in text) { "Input text cannot contain NUL" }
        val encoded = try {
            Charsets.UTF_8.newEncoder().onMalformedInput(CodingErrorAction.REPORT).onUnmappableCharacter(CodingErrorAction.REPORT).encode(CharBuffer.wrap(text))
        } catch (_: java.nio.charset.CharacterCodingException) {
            throw IllegalArgumentException("Invalid Unicode input")
        }
        require(encoded.remaining() <= MAX_TEXT) { "Input text too large" }
        return ByteArray(encoded.remaining()).also { encoded.get(it) }
    }
    fun action(name: String): ByteArray {
        require(actionName.matches(name)) { "Invalid input action name" }
        return name.toByteArray(Charsets.US_ASCII)
    }
}
