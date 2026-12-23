package dev.shayna.voiceportal

import android.system.Os
import android.system.OsConstants
import android.util.JsonReader
import android.util.JsonToken
import java.io.DataInputStream
import java.io.IOException
import java.io.StringReader
import java.net.InetAddress
import java.nio.ByteBuffer

/** These classes deliberately have no generated toString containing credentials. */
internal class PairOffer(val hosts: List<String>, val port: Int, val pin: String, val code: String)
internal class PairProfile(
    val host: String, val port: Int, val pin: String, val token: String,
    val inputPort: Int?, val inputToken: String?,
)

internal enum class PairResult {
    SAVED, SAVED_NO_ACK, INVALID_CODE, EXPIRED, USED, UNREACHABLE, IDENTITY, INTERRUPTED, INVALID_REPLY, SAVE_FAILED, CANCELLED,
}

internal object PairingProtocol {
    private val hex64 = Regex("[0-9a-f]{64}")
    private val inputHex = Regex("[0-9a-fA-F]{32}")

    // Only wrap in-memory decoding. A short network read still means delivery was interrupted.
    private inline fun <T> decode(block: () -> T): T = try {
        block()
    } catch (_: IOException) {
        throw IllegalArgumentException("Malformed pairing data")
    }

    private fun fields(json: String, field: JsonReader.(String) -> Unit) = decode {
        JsonReader(StringReader(json)).use { reader ->
            val seen = mutableSetOf<String>()
            reader.beginObject()
            while (reader.hasNext()) {
                val key = reader.nextName()
                require(seen.add(key))
                reader.field(key)
            }
            reader.endObject()
            require(reader.peek() == JsonToken.END_DOCUMENT)
        }
    }

    private fun JsonReader.string(): String {
        require(peek() == JsonToken.STRING)
        return nextString()
    }

    private fun JsonReader.port(): Int {
        require(peek() == JsonToken.NUMBER)
        return nextString().toInt().also { require(it in 1..65535) }
    }

    fun parse(text: String): PairOffer {
        require(text.length <= 1024 && text.startsWith("VP1:"))
        val hosts = mutableListOf<String>()
        val addresses = mutableSetOf<InetAddress>()
        var port: Int? = null
        var pin: String? = null
        var code: String? = null
        fields(text.substring(4)) { key ->
            when (key) {
                "hosts" -> {
                    beginArray()
                    while (hasNext()) {
                        val host = string()
                        require(host.length in 2..45 && host.all { it in "0123456789abcdefABCDEF:." })
                        val family = if (':' in host) OsConstants.AF_INET6 else OsConstants.AF_INET
                        val ip = requireNotNull(Os.inet_pton(family, host))
                        require(!ip.isAnyLocalAddress && !ip.isMulticastAddress && !ip.isLinkLocalAddress)
                        require(hosts.size < 8 && addresses.add(ip))
                        hosts += host
                    }
                    endArray()
                }
                "port" -> port = port()
                "pin" -> pin = string().also { require(hex64.matches(it)) }
                "code" -> code = string().also { require(hex64.matches(it)) }
                else -> error("Unexpected pairing field")
            }
        }
        require(hosts.isNotEmpty())
        return PairOffer(hosts, requireNotNull(port), requireNotNull(pin), requireNotNull(code))
    }

    fun receive(input: DataInputStream, offer: PairOffer, host: String, save: (PairProfile) -> Boolean): PairResult {
        require(input.readInt() == 0x56505231) // VPR1
        val size = input.readInt()
        require(size in 2..4096)
        val bytes = ByteArray(size)
        input.readFully(bytes)
        val body = decode { Charsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(bytes)).toString() }
        var status: String? = null
        var port: Int? = null
        var token: String? = null
        var inputPort: Int? = null
        var inputToken: String? = null
        fields(body) { key ->
            when (key) {
                "status" -> status = string()
                "port" -> port = port()
                "token" -> token = string()
                "input_port" -> inputPort = port()
                "input_token" -> inputToken = string()
                else -> error("Unexpected pairing reply")
            }
        }
        when (status) {
            "expired" -> return PairResult.EXPIRED
            "used" -> return PairResult.USED
            "invalid" -> return PairResult.INVALID_CODE
            "ok" -> Unit
            else -> return PairResult.INVALID_REPLY
        }
        val audio = requireNotNull(token)
        require(audio.isNotEmpty() && audio == audio.trim() && '\u0000' !in audio && Charsets.UTF_8.newEncoder().canEncode(audio))
        require(audio.toByteArray().size in 1..32)
        require((inputPort == null) == (inputToken == null))
        inputToken?.let { require(!it.equals(audio, ignoreCase = true) && inputHex.matches(it)) }
        val profile = PairProfile(host, requireNotNull(port), offer.pin, audio, inputPort, inputToken)
        return if (save(profile)) PairResult.SAVED else PairResult.SAVE_FAILED
    }
}
