package dev.shayna.voiceportal.ui

import dev.shayna.voiceportal.ChainState
import dev.shayna.voiceportal.LostPackets
import dev.shayna.voiceportal.MicSnapshot
import dev.shayna.voiceportal.MicSource
import dev.shayna.voiceportal.MicState
import java.util.Locale

// What the Mic face says and how its keys look, worked out from one snapshot without views.

/** The numbers under the chain. [lost] is empty if there is nothing to count. */
internal data class MicStats(val rate: String, val age: String, val lost: String)

/** How a key looks at one moment. */
internal data class MicKey(val label: String, val sub: String, val look: Look)

internal fun micStats(mic: MicSnapshot): MicStats = MicStats(
    rate = when (mic.state) {
        // Without a running microphone there is nothing to count, but the sentence says how things are.
        MicState.OFF, MicState.FAILED -> mic.detail
        else -> micRate(mic.kbPerSecond) + (if (mic.muted) " of silence" else "") + " · ${mic.packetsPerSecond} packets/s"
    },
    age = micAge(mic),
    lost = when {
        mic.state == MicState.OFF || mic.state == MicState.FAILED -> ""
        else -> mic.lost?.let(::micLost) ?: "losses not known yet"
    },
)

internal fun micRate(kbPerSecond: Double) = String.format(Locale.ROOT, if (kbPerSecond < 10) "%.1f kB/s" else "%.0f kB/s", kbPerSecond)

private fun micLost(lost: LostPackets) = "${lost.dropped} dropped · ${lost.late} late · ${lost.rejected} rejected"

private fun micAge(mic: MicSnapshot): String {
    val seconds = mic.checkedSecondsAgo ?: return if (mic.checking) "checking…" else "not checked"
    return when {
        seconds < 2 -> "checked just now"
        seconds < 120 -> "checked $seconds s ago"
        else -> "checked ${seconds / 60} min ago"
    }
}

/**
 * The mute key. It does the same thing whether the microphone runs or not: a thumb that finds it
 * without looking may silence the phone, but never start it.
 */
internal fun micMuteKey(mic: MicSnapshot): MicKey = when {
    mic.muted -> MicKey("Unmute", when (mic.state) {
        MicState.OFF -> "mic is off, starts muted"
        MicState.FAILED -> "mic has stopped"
        else -> "sending silence"
    }, Look.WARNING)
    else -> when (mic.state) {
        MicState.OFF -> MicKey("Mute", "mic is off", Look.NORMAL)
        MicState.STARTING -> MicKey("Mute", "mic is starting", Look.NORMAL)
        MicState.FAILED -> MicKey("Mute", "mic has stopped", Look.DANGER)
        else -> MicKey("Mute", "mic is live", Look.ARMED)
    }
}

/** The check key. [asked] is true from the tap until the answer is there. */
internal fun micCheckKey(mic: MicSnapshot, asked: Boolean): MicKey = MicKey("Check PC",
    if (asked) "asking ${mic.computer.ifEmpty { "it" }}…" else if (mic.checkedSecondsAgo == null) "not checked yet" else mic.chain.pc.text,
    when (mic.chain.pc.state) { ChainState.FAILED -> Look.DANGER; ChainState.WARN -> Look.WARNING; else -> Look.NORMAL })

/**
 * The key of a source. It has room for two short words: which microphone or what for, and what sets it
 * apart from the others.
 */
internal fun micSourceKey(source: MicSource): MicKey {
    val (label, sub) = when (source.code) {
        "MIC" -> "Bottom" to "raw"
        "VOICE_COMMUNICATION" -> "Bottom" to "processed"
        "CAMCORDER" -> "Top" to "camcorder"
        "VOICE_RECOGNITION" -> "Speech" to "recognition"
        "UNPROCESSED" -> "No filter" to "unprocessed"
        else -> source.name to ""
    }
    return MicKey(label, sub, when {
        source.error != null && source.selected -> Look.DANGER
        !source.selected -> Look.NORMAL
        source.running && source.arrives == false -> Look.WARNING
        else -> Look.ARMED
    })
}

/** Everything about one source, for the details. */
internal fun micSourceLine(source: MicSource): String {
    source.error?.let { return "Stopped: $it." }
    if (!source.running) return if (source.selected) "Starts with the microphone." else "Off."
    return listOfNotNull(
        source.pcSource?.let { "goes to $it" },
        source.port?.let { "port $it" },
        micRate(source.kbPerSecond),
        "${source.packetsPerSecond} packets/s",
        "loudness ${(source.peak * 100).toInt()}%",
        when (source.arrives) { true -> "arrives"; false -> "does not arrive"; null -> null },
        when (source.read) { true -> "an app reads it"; false -> "no app reads it"; null -> null },
        source.lost?.let(::micLost),
    ).joinToString(" · ")
}
