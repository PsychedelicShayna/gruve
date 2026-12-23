package dev.shayna.voiceportal

import java.nio.ByteBuffer
import java.nio.ByteOrder

/**
 * Clipboard control request, mirroring clipproto.go in the daemon; keep them in
 * sync. The daemon pins the bytes in link/testdata/clipboard-vectors.txt and so
 * does apps/phone/protocol-test.
 *
 * One TCP connection to the daemon's base port carries one request, big-endian:
 *
 *     0   4  magic "VPCL"
 *     4   1  version (1)
 *     5   1  op (1 = set clipboard text)
 *     6   1  paste method, see [METHODS] (0 = the daemon's paste_method)
 *     7   1  reserved (0)
 *     8   4  payload length in bytes, at most [MAX_TEXT]
 *     12 32  token, zero-padded
 *     44  n  UTF-8 text, no NUL
 *
 * The daemon answers with one status byte, see [statusText]. This file has no
 * Android imports so it can be tested with plain kotlinc.
 */
object ClipboardFrame {
    const val HEADER_LEN = 44
    const val TOKEN_LEN = 32
    const val VERSION = 1
    const val OP_SET_TEXT = 1
    const val MAX_TEXT = 1 shl 20

    /** Paste methods in wire-code order; index = code. */
    val METHODS = listOf(
        "PC default",
        "Ctrl+V",
        "Ctrl+Shift+V",
        "Ctrl+Insert",
        "Plain p key",
        "Type the text",
        "Clipboard only",
    )

    const val OK = 0
    const val BUSY = 7

    fun statusText(status: Int): String = when (status) {
        0 -> "Pasted on the PC"
        1 -> "PC rejected the request (malformed)"
        2 -> "PC rejected the token"
        3 -> "Clipboard bridge is off in the PC config"
        4 -> "Text is too large for the PC"
        5 -> "PC clipboard update failed. Check the GRUVE receiver log."
        6 -> "PC clipboard set, but the paste keypress failed"
        7 -> "PC is busy, try again"
        else -> "Unknown PC reply $status"
    }

    /** True when the PC has the text on its clipboard, even if the paste itself failed. */
    fun clipboardSet(status: Int) = status == 0 || status == 6

    fun encode(method: Int, token: String, text: String): ByteArray {
        require(method in METHODS.indices) { "unknown paste method $method" }
        val tokenBytes = token.toByteArray(Charsets.UTF_8)
        require(tokenBytes.size <= TOKEN_LEN) { "token longer than $TOKEN_LEN bytes" }
        require('\u0000' !in text) { "text contains NUL" }
        val payload = text.toByteArray(Charsets.UTF_8)
        require(payload.size <= MAX_TEXT) { "text is ${payload.size} bytes, limit is $MAX_TEXT" }

        val frame = ByteArray(HEADER_LEN + payload.size)
        val b = ByteBuffer.wrap(frame).order(ByteOrder.BIG_ENDIAN)
        b.put("VPCL".toByteArray(Charsets.US_ASCII))
        b.put(VERSION.toByte())
        b.put(OP_SET_TEXT.toByte())
        b.put(method.toByte())
        b.put(0)
        b.putInt(payload.size)
        b.put(tokenBytes)
        b.position(HEADER_LEN)
        b.put(payload)
        return frame
    }
}
