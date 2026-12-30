package dev.shayna.voiceportal.ui

import dev.shayna.voiceportal.ComputerProfile
import dev.shayna.voiceportal.PinnedTls
import dev.shayna.voiceportal.Streamer
import javax.net.ssl.SSLPeerUnverifiedException

/** What stands in the form for a computer, exactly as typed, and the rules it has to follow. */
internal data class ComputerDraft(
    val name: String = "",
    val host: String = "",
    val port: String = AUDIO_PORT.toString(),
    val token: String = "",
    val pin: String = "",
    val inputHost: String = "",
    val inputPort: String = INPUT_PORT.toString(),
    val inputToken: String = "",
) {
    enum class Place { NAME, HOST, PORT, TOKEN, PIN, INPUT_HOST, INPUT_PORT, INPUT_TOKEN }

    sealed interface Checked {
        data class Good(val profile: ComputerProfile) : Checked
        data class Bad(val place: Place, val text: String) : Checked
    }

    /**
     * Turns the text into a profile or says what is wrong first, from the top. [sources] is how many
     * microphone sources are switched on, because each needs a port of its own. [emptying] allows a
     * computer without any token, which is how the access of a saved one is taken away.
     */
    fun check(sources: Int, emptying: Boolean): Checked {
        fun bad(place: Place, text: String) = Checked.Bad(place, text)
        val address = host.trim()
        val audio = token.trim()
        val input = inputToken.trim()
        val nothing = audio.isEmpty() && input.isEmpty()

        if (address.isEmpty()) return bad(Place.HOST, "Enter the address of the PC.")
        val audioPort = port.trim().toIntOrNull()?.takeIf { it in PORTS } ?: return bad(Place.PORT, "From 1 to 65535.")
        val highest = 65536 - Streamer.SOURCES.size
        if (audio.isNotEmpty() && sources > 1 && audioPort > highest)
            return bad(Place.PORT, "At most $highest while several sources are on.")
        if (token.isNotEmpty() && audio.isEmpty()) return bad(Place.TOKEN, "There are only spaces in it. Enter the token or clear the field.")
        if (audio.toByteArray(Charsets.UTF_8).size > MOST_TOKEN_BYTES) return bad(Place.TOKEN, "A token has at most $MOST_TOKEN_BYTES characters.")
        if (nothing && !emptying && inputToken.isEmpty()) return bad(Place.TOKEN, "Enter this token, or the one for trackpad and keys below, or both.")
        val identity = if (nothing && pin.isBlank()) "" else try { PinnedTls.normalizePin(pin) } catch (_: SSLPeerUnverifiedException) {
            return bad(Place.PIN, "The identity has 64 characters, digits and a to f.")
        }

        if (inputToken.isNotEmpty() && input.isEmpty()) return bad(Place.INPUT_TOKEN, "There are only spaces in it. Enter the token or clear the field.")
        val remotePort = inputPort.trim().toIntOrNull()?.takeIf { it in PORTS }
        if (input.isNotEmpty()) {
            if (inputHost.isBlank()) return bad(Place.INPUT_HOST, "Enter the address. It is mostly the same as above.")
            if (remotePort == null) return bad(Place.INPUT_PORT, "From 1 to 65535.")
            if (!input.matches(INPUT_TOKEN)) return bad(Place.INPUT_TOKEN, "This token has 32 characters, digits and a to f.")
            if (input == audio) return bad(Place.INPUT_TOKEN, "It has to be another one than the token above.")
        }
        return Checked.Good(ComputerProfile(address, audioPort, audio, identity, inputHost.trim(), remotePort, input))
    }

    /** Without the tokens, so that they cannot end up in a log. */
    override fun toString() = "ComputerDraft($name, $host:$port, input $inputHost:$inputPort)"

    companion object {
        private const val AUDIO_PORT = 47225
        private const val INPUT_PORT = 47230
        private const val MOST_TOKEN_BYTES = 32
        private val PORTS = 1..65535
        private val INPUT_TOKEN = Regex("[0-9a-fA-F]{32}")

        /** Profiles from before input had an address of its own used the one of the microphone. */
        fun of(name: String, saved: ComputerProfile) = ComputerDraft(name, saved.host, saved.port.toString(), saved.token, saved.serverPin,
            saved.inputHost.ifEmpty { saved.host }, (saved.inputPort ?: INPUT_PORT).toString(), saved.inputToken)
    }
}
