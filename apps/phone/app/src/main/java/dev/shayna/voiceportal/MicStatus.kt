package dev.shayna.voiceportal

/** Network receipt and delivery into the PC audio source are separate observations. */
enum class PcOutput {
    WAITING, BLOCKED, FLOWING, UNCONFIRMED;

    companion object {
        fun from(state: String, advanced: Boolean) = when {
            state == "backpressured" -> BLOCKED
            state == "no_consumer" -> WAITING
            state == "ready" && advanced -> FLOWING
            else -> UNCONFIRMED
        }
    }
}

internal enum class MicStatus(val title: String, val detail: String) {
    SETUP("Microphone off", "Connect a computer"),
    OFF("Microphone off", "Audio settings"),
    STARTING("Starting mic", "Opening capture"),
    FAILED("Stream failed", "Check audio details"),
    PARTIAL("Some streams failed", "Check audio details"),
    CHECKING("Sending audio", "Checking the PC…"),
    STALE("Sending audio", "PC check expired"),
    UNCONFIRMED("Sending audio", "PC receipt unconfirmed"),
    SOME("Sending audio", "Some streams unconfirmed"),
    WAITING("PC receiving", "No app using PC mic"),
    BLOCKED("PC receiving", "Output falling behind"),
    RECEIVED("PC receiving", "Output unconfirmed"),
    LIVE("Phone mic sending", "PC writing to virtual mic"),
}

internal const val HEALTH_FRESH_MS = 10_000L

internal fun idleHealth(ageMs: Long?, audioHealthy: Boolean?): String = when {
    ageMs == null -> "PC not checked"
    ageMs > HEALTH_FRESH_MS -> "PC check expired"
    audioHealthy == true -> "PC ready"
    audioHealthy == false -> "PC audio unavailable"
    else -> "PC not confirmed"
}

internal fun micStatus(
    configured: Boolean, sources: Int, failures: Int, sending: Int,
    ageMs: Long?, outputs: List<PcOutput?>,
): MicStatus = when {
    sources == 0 -> if (configured) MicStatus.OFF else MicStatus.SETUP
    failures == sources -> MicStatus.FAILED
    failures > 0 -> MicStatus.PARTIAL
    sending < sources -> MicStatus.STARTING
    ageMs == null -> MicStatus.CHECKING
    ageMs > HEALTH_FRESH_MS -> MicStatus.STALE
    outputs.none { it != null } -> MicStatus.UNCONFIRMED
    outputs.size != sources || null in outputs -> MicStatus.SOME
    PcOutput.BLOCKED in outputs -> MicStatus.BLOCKED
    outputs.all { it == PcOutput.WAITING } -> MicStatus.WAITING
    PcOutput.FLOWING in outputs -> MicStatus.LIVE
    else -> MicStatus.RECEIVED
}
