package dev.shayna.voiceportal

import java.util.Locale

enum class MicState {
    OFF,
    /** Asked to run, and not every source has sent something yet. */
    STARTING,
    LIVE,
    /** Runs and sends silence. */
    MUTED,
    /** Should run, and no source does. */
    FAILED,
}

enum class ChainState {
    /** Not in use, because the microphone is off. */
    OFF,
    /** Nobody asked, or the answer is too old. */
    UNKNOWN,
    /** In order, with nothing to do yet. */
    WAITING,
    ON,
    /** Works, but not as it should. */
    WARN,
    FAILED,
}

/** [text] is two or three plain words, such as "sending silence" or "no app". */
data class ChainStep(val state: ChainState, val text: String)

/** The way of the sound: this phone, the PC's receiver, the PC's virtual microphone, the app that reads it. */
data class MicChain(val phone: ChainStep, val pc: ChainStep, val virtualMic: ChainStep, val reader: ChainStep) {
    val steps get() = listOf(phone, pc, virtualMic, reader)
}

/** What the user can do about a problem. [label] fits on a button. */
enum class MicFix(val label: String) {
    PAIR("Pair a computer"),
    ALLOW_MIC("Allow the microphone"),
    /** [MicControl.start] */
    RESTART("Restart the mic"),
    /** [MicControl.check] */
    CHECK("Check again"),
    /** Show the source chips. */
    SOURCES("Choose sources"),
}

data class MicProblem(val text: String, val fix: MicFix)

/** One of the phone's audio sources. Without a running capture all numbers are zero. */
data class MicSource(
    /** For [MicControl.setSource]. */
    val id: Int,
    /** "Bottom mic, raw" */
    val name: String,
    /** Android's name for it, "MIC" */
    val code: String,
    /** The user wants it. */
    val selected: Boolean,
    /** It is captured now and has not failed. */
    val running: Boolean,
    /** The PC input it goes to. Null if it is not captured. */
    val port: Int?,
    val pcSource: String?,
    /** Loudness of the last 20 ms, 0 to 1. */
    val peak: Float,
    val kbPerSecond: Double,
    val packetsPerSecond: Int,
    /** Whether the PC receives it. Null if that is not known. */
    val arrives: Boolean?,
    /** Whether an app on the PC reads it. Null if that is not known. */
    val read: Boolean?,
    val lost: LostPackets?,
    /** In plain words. */
    val error: String?,
)

/** Counted by the PC, from the first check of this capture on. */
data class LostPackets(
    /** The reading app was too slow for them. */
    val dropped: Long,
    val late: Long,
    /** Not genuine, or the PC was listening to another phone. */
    val rejected: Long,
) {
    operator fun plus(other: LostPackets) = LostPackets(dropped + other.dropped, late + other.late, rejected + other.rejected)
}

/** The receiver counts from its own start. This counts from the first answer it is given. */
internal class LossMeter {
    private var port = 0
    private var start = Doctor.Counts(0, 0, 0, 0, 0, 0)
    private var last = Long.MAX_VALUE

    fun lost(port: Int, now: Doctor.Counts): LostPackets {
        // Another port is another receiver with its own counts. One that has received less than before began again.
        if (port != this.port) start = now else if (now.received < last) start = Doctor.Counts(0, 0, 0, 0, 0, 0)
        this.port = port
        last = now.received
        val grown = now - start
        return LostPackets(grown.dropped, grown.late, grown.rejected)
    }
}

/** Everything the screen shows about the microphone, at one moment. Two equal ones look the same. */
data class MicSnapshot(
    val state: MicState,
    val muted: Boolean,
    /** An address, an identity and a token are saved. */
    val configured: Boolean,
    val computer: String,
    /** For the status line: "mic live · 96 kB/s". */
    val line: String,
    /** The same as a heading, and one sentence that says what it means. */
    val title: String,
    val detail: String,
    val problem: MicProblem?,
    val chain: MicChain,
    /** All sources, in display order. */
    val sources: List<MicSource>,
    /** Sent by all sources together. */
    val kbPerSecond: Double,
    val packetsPerSecond: Int,
    /** All sources together. Null if the PC has not said it yet. */
    val lost: LostPackets?,
    /** A check is running or about to. */
    val checking: Boolean,
    /** Null if there was no check yet. After [HEALTH_FRESH_MS] the snapshot no longer builds on it. */
    val checkedSecondsAgo: Int?,
    /** The names the computer accepts for host actions. Null if it has not been asked, empty if it has none. */
    val hostActions: List<String>?,
    /** Null as long as the computer has not said it. */
    val clipboardEnabled: Boolean?,
    /** The last check with all its numbers, for whoever wants to look closer. Empty if there is none. */
    val report: String,
) {
    /** Captures, or is about to. */
    val streaming get() = state != MicState.OFF
}

/** A copy of what one [Streamer] says about itself, because its thread keeps changing that. */
internal data class Capture(
    val id: Int,
    val port: Int,
    val peak: Int = 0,
    val packetsPerSecond: Int = 0,
    val kbPerSecond: Double = 0.0,
    val sending: Boolean = true,
    val error: String? = null,
) {
    val name get() = Streamer.shortName(id)
}

/** Everything that [micSnapshot] looks at. [results] are the answers of the last check, [ageMs] is its age. */
internal data class MicFacts(
    val computer: String,
    val basePort: Int,
    /** An address and an identity are saved. */
    val paired: Boolean,
    val tokenValid: Boolean,
    val permitted: Boolean,
    val denied: Boolean,
    val muted: Boolean,
    val selected: List<Int>,
    val starting: Boolean,
    val capture: List<Capture>,
    val results: List<Doctor.Result> = emptyList(),
    val ageMs: Long? = null,
    val checking: Boolean = false,
    /** By [Capture.name]. */
    val lost: Map<String, LostPackets> = emptyMap(),
    /** The last answer that was one, even if it is old. */
    val pc: Doctor.Pc? = null,
)

/** The error of a [Streamer] for people. [report] keeps the original. */
internal fun captureError(error: String, computer: String): String = when {
    "AudioRecord" in error -> "the phone did not hand it over; another app may be using it"
    "rejected (2)" in error -> "$computer does not accept this phone"
    "pin mismatch" in error -> "the computer that answers is not the paired one"
    listOf("switch failed", "connect", "resolve host", "timed out", "audio key").any { error.contains(it, ignoreCase = true) } -> "$computer has no working input for it"
    else -> error.removePrefix("capture / encrypted transport: ").removePrefix("Encrypted audio renewal failed: ").removeSuffix("; restart streaming")
}

private fun rate(value: Double) = String.format(Locale.ROOT, if (value < 10) "%.1f kB/s" else "%.0f kB/s", value)

private fun name(id: Int) = Streamer.SOURCES[id].first.substringBefore(" (")

internal fun micSnapshot(f: MicFacts): MicSnapshot {
    val pc = f.computer.ifBlank { "the PC" }
    val capture = f.capture
    val failed = capture.filter { it.error != null }
    val working = capture.filter { it.error == null }
    val fresh = f.results.takeIf { f.ageMs != null && f.ageMs <= HEALTH_FRESH_MS }.orEmpty()
    val base = fresh.firstOrNull { it.port == f.basePort } ?: fresh.firstOrNull()
    fun answer(source: Capture) = fresh.firstOrNull { it.name == source.name }
    val configured = f.paired && f.tokenValid

    val status = if (capture.isEmpty() && f.starting) MicStatus.STARTING else micStatus(configured || capture.isNotEmpty(), capture.size,
        failed.size, capture.count { it.sending }, f.ageMs, capture.map { answer(it)?.output })
    val state = when (status) {
        MicStatus.SETUP, MicStatus.OFF -> MicState.OFF
        MicStatus.FAILED -> MicState.FAILED
        MicStatus.STARTING -> MicState.STARTING
        else -> if (f.muted) MicState.MUTED else MicState.LIVE
    }
    val off = state == MicState.OFF

    val problem = when {
        off && !configured -> MicProblem(if (f.paired) "The saved token for $pc is not valid. Pair it again." else "No computer is set up yet.", MicFix.PAIR)
        f.denied || base?.failure == Doctor.Failure.REJECTED || (failed.isNotEmpty() && failed.all { "rejected (2)" in it.error!! }) ->
            MicProblem("$pc does not accept this phone any more. Pair it again.", MicFix.PAIR)
        base?.failure == Doctor.Failure.IDENTITY ->
            MicProblem("What answers for $pc is not the computer that was paired. If you set it up anew, pair it again.", MicFix.PAIR)
        state == MicState.FAILED -> if (base?.failure == Doctor.Failure.UNREACHABLE)
            MicProblem("The microphone stopped, and $pc does not answer. Check that it is on and that both are in the same network or VPN.", MicFix.RESTART)
            else MicProblem("The microphone stopped: ${captureError(failed.first().error!!, pc)}.", MicFix.RESTART)
        failed.isNotEmpty() -> MicProblem(failed.joinToString(" ") { "${name(it.id)} stopped: ${captureError(it.error!!, pc)}." }, MicFix.SOURCES)
        off && !f.permitted -> MicProblem("GRUVE may not use the microphone yet.", MicFix.ALLOW_MIC)
        base?.failure == Doctor.Failure.UNREACHABLE ->
            MicProblem("$pc does not answer. Check that it is on and that both are in the same network or VPN.", MicFix.CHECK)
        base?.failure == Doctor.Failure.OTHER -> MicProblem("$pc answered, but the check did not work.", MicFix.CHECK)
        base?.audioHealthy == false ->
            MicProblem("The microphone receiver on $pc does not work${base.audioError?.let { " ($it)" } ?: ""}. Restart it there, then check again.", MicFix.CHECK)
        status == MicStatus.UNCONFIRMED && base?.audioHealthy == true ->
            MicProblem(if (base.otherSender) "$pc gets sound, but not from this phone. Another phone may be sending to it."
                else "$pc answers, but no sound arrives there. A firewall may block UDP port ${base.port}.", MicFix.CHECK)
        else -> null
    }

    val arriving = working.filter { answer(it)?.receiving == true }
    val outputs = working.mapNotNull { answer(it)?.output }
    val readers = working.mapNotNull { answer(it)?.reader }
    val chain = MicChain(
        phone = when {
            off -> ChainStep(ChainState.OFF, "mic off")
            state == MicState.FAILED -> ChainStep(ChainState.FAILED, "stopped")
            state == MicState.STARTING -> ChainStep(ChainState.WAITING, "starting")
            f.muted -> ChainStep(ChainState.WARN, "sending silence")
            failed.isNotEmpty() -> ChainStep(ChainState.WARN, "${working.size} of ${capture.size} send")
            else -> ChainStep(ChainState.ON, "sending")
        },
        pc = when {
            base == null -> ChainStep(ChainState.UNKNOWN, if (f.checking) "checking" else if (f.ageMs == null) "not checked" else "check too old")
            base.failure == Doctor.Failure.UNREACHABLE -> ChainStep(ChainState.FAILED, "no answer")
            base.failure == Doctor.Failure.REJECTED -> ChainStep(ChainState.FAILED, "refuses")
            base.failure == Doctor.Failure.IDENTITY -> ChainStep(ChainState.FAILED, "wrong PC")
            base.failure != null -> ChainStep(ChainState.UNKNOWN, "cannot tell")
            base.audioHealthy == false -> ChainStep(ChainState.FAILED, "not working")
            working.isEmpty() || state == MicState.STARTING -> ChainStep(ChainState.WAITING, "ready")
            arriving.isEmpty() -> ChainStep(ChainState.WARN, "nothing arrives")
            arriving.size < working.size -> ChainStep(ChainState.WARN, "${arriving.size} of ${working.size} arrive")
            else -> ChainStep(ChainState.ON, "receiving")
        },
        virtualMic = when {
            off -> ChainStep(ChainState.OFF, "not in use")
            PcOutput.BLOCKED in outputs -> ChainStep(ChainState.WARN, "falls behind")
            PcOutput.FLOWING in outputs -> ChainStep(ChainState.ON, "getting sound")
            PcOutput.WAITING in outputs -> ChainStep(ChainState.WAITING, "waiting")
            else -> ChainStep(ChainState.UNKNOWN, "not known")
        },
        reader = when {
            off -> ChainStep(ChainState.OFF, "none")
            true in readers -> ChainStep(ChainState.ON, "listening")
            readers.isNotEmpty() -> ChainStep(ChainState.WAITING, "no app")
            else -> ChainStep(ChainState.UNKNOWN, "not known")
        },
    )

    val kb = working.sumOf { it.kbPerSecond }
    val sound = if (f.muted) "the silence" else "it"
    val (title, detail) = when (status) {
        MicStatus.SETUP -> "Microphone off" to "Set up a computer first."
        MicStatus.OFF -> "Microphone off" to when {
            base == null -> "Nothing is sent."
            base.audioHealthy == true -> "$pc is ready for it."
            base.failure == Doctor.Failure.HEALTH_OFF -> "$pc answers. Its health checks are switched off."
            else -> "Nothing is sent."
        }
        MicStatus.STARTING -> "Microphone starting" to "Connecting to $pc."
        MicStatus.FAILED -> "Microphone stopped" to "Nothing is sent."
        MicStatus.PARTIAL -> "Some sources stopped" to "${working.size} of ${capture.size} still send to $pc."
        MicStatus.CHECKING -> "Microphone on" to "Checking whether $pc hears it."
        MicStatus.STALE -> "Microphone on" to "The last check of $pc is too old to say whether it hears it."
        MicStatus.UNCONFIRMED -> if (base?.failure == Doctor.Failure.HEALTH_OFF)
            "Microphone on" to "$pc has its health checks switched off, so the phone cannot tell whether it hears it."
            else "Microphone on, not heard" to "Nothing shows that $pc receives it."
        MicStatus.SOME -> "Microphone on" to "${arriving.size} of ${capture.size} sources arrive on $pc."
        MicStatus.WAITING -> "Microphone on" to "$pc receives $sound. No app there is listening right now."
        MicStatus.BLOCKED -> "Microphone on" to "$pc receives $sound, but the app that listens is too slow and loses parts."
        MicStatus.RECEIVED -> "Microphone on" to "$pc receives $sound. It is not clear yet whether an app listens."
        MicStatus.LIVE -> "Microphone live" to "An app on $pc is listening."
    }

    return MicSnapshot(
        state = state,
        muted = f.muted,
        configured = configured,
        computer = f.computer,
        line = when (state) {
            MicState.OFF -> "mic off"
            MicState.STARTING -> "mic starting"
            MicState.FAILED -> "mic stopped"
            MicState.MUTED -> "muted"
            MicState.LIVE -> (if (chain.pc.state == ChainState.FAILED || arriving.isEmpty() && chain.pc.state == ChainState.WARN) "mic not heard" else "mic live") + " · ${rate(kb)}"
        },
        title = if (state == MicState.MUTED) "Muted" else title,
        detail = detail,
        problem = problem,
        chain = chain,
        sources = Streamer.SOURCES.indices.map { id ->
            val source = capture.firstOrNull { it.id == id }
            val running = source != null && source.error == null
            val answer = source?.let(::answer)
            MicSource(id, name(id), Streamer.shortName(id), id in f.selected, running, source?.port,
                source?.let { answer?.pc?.sourceName ?: Streamer.pcSourceName((it.port - f.basePort).coerceIn(0, 4)) },
                if (running) source!!.peak / 32767f else 0f, if (running) source!!.kbPerSecond else 0.0, if (running) source!!.packetsPerSecond else 0,
                answer?.takeIf { running && it.failure == null }?.receiving, answer?.takeIf { running }?.reader,
                source?.let { f.lost[it.name] }, source?.error?.let { captureError(it, pc) })
        },
        kbPerSecond = kb,
        packetsPerSecond = working.sumOf { it.packetsPerSecond },
        lost = capture.mapNotNull { f.lost[it.name] }.reduceOrNull(LostPackets::plus),
        checking = f.checking,
        checkedSecondsAgo = f.ageMs?.let { (it / 1000).toInt() },
        hostActions = f.pc?.actions,
        clipboardEnabled = f.pc?.clipboardEnabled,
        report = f.results.joinToString("\n\n") { "${it.name} · port ${it.port}\n${it.detail}" },
    )
}
