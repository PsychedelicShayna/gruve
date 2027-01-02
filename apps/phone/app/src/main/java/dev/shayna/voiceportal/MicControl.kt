package dev.shayna.voiceportal

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.SharedPreferences
import android.content.pm.PackageManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import java.util.WeakHashMap
import java.util.concurrent.Callable
import java.util.concurrent.Executors

/** What became of a start. */
enum class MicStart {
    STARTED,
    /** It runs already. */
    RUNNING,
    /** The user switched it off, so it does not start by itself. */
    DISABLED,
    /** No computer is saved, or its address or token cannot be used. */
    NOT_SET_UP,
    /** Ask for [MicControl.missingPermissions], then call [MicControl.permissionsAnswered]. */
    NEEDS_PERMISSION,
    /** The user said no to the microphone. If Android does not ask again, only its settings help. */
    REFUSED,
}

/** What became of a change of the sources. */
enum class SourceChange {
    OK,
    /** It was the only one left. */
    LAST_ONE,
    /** Together with the base port it would need a port above 65535. */
    NO_PORT,
}

/**
 * The microphone of this phone for the active computer: start, stop, mute, sources, and what the
 * computer says about it. Knows no views. [StreamService] captures and sends, and goes on when the
 * screen is gone. Everything here runs on the main thread.
 *
 * Call [resume] when the screen becomes visible and [pause] when it goes away. In between, the
 * computer is asked every five seconds while the microphone runs or [watching] is set.
 *
 * It keeps only the application's context, so it can be handed to the next activity over a rotation.
 * A new one works as well: it finds the running microphone and asks the computer again. It only
 * loses a start that was still waiting for a permission.
 */
class MicControl(context: Context, private val prefs: SharedPreferences = context.getSharedPreferences("settings", Context.MODE_PRIVATE)) {
    private val context = context.applicationContext
    private val handler = Handler(Looper.getMainLooper())
    private var resumed = false

    /**
     * Gets every snapshot that differs from the last one, up to two each second between [resume] and
     * [pause]. Read [snapshot] to begin with. An activity that goes away must take its own out.
     */
    var onChanged: ((MicSnapshot) -> Unit)? = null

    /** What the microphone does now. */
    var snapshot: MicSnapshot
        private set

    /** The sources that are captured now, for the spectrogram. Each keeps its own history. */
    val streamers: List<Streamer> get() = StreamService.streamers

    /** Set it while something is visible that shows the computer's answers: the Mic face, or the host actions. */
    var watching = false
        set(value) {
            val opened = value && !field
            field = value
            if (opened) check()
        }

    private var results: List<Doctor.Result> = emptyList()
    private var lost: Map<String, LostPackets> = emptyMap()
    private var checkedAt: Long? = null
    private var pc: Doctor.Pc? = null
    private var nextCheck = 0L
    private var asked = false
    /** The generation whose check is running. An answer from an earlier one counts for nothing. */
    private var running: Int? = null
    private var generation = 0

    /** When the service was told to start. It has no sources until it gets to it. */
    private var launchedAt: Long? = null
    /** The service was told to stop, and still has sources. */
    private var stopping = false
    /** Start again as soon as it has stopped. */
    private var restart = false
    private var waitingForPermission = false

    init {
        snapshot = build()
    }

    private val tick = object : Runnable {
        override fun run() {
            handler.removeCallbacks(this)
            settle()
            poll()
            publish()
            if (resumed) handler.postDelayed(this, TICK_MS)
        }
    }

    fun resume() {
        resumed = true
        if (streamers.isEmpty()) forget()
        nextCheck = 0
        tick.run()
    }

    fun pause() {
        resumed = false
        handler.removeCallbacks(tick)
    }

    // ------------------------------------------------------------ start and stop

    /** The microphone permission, and the one for the notification that belongs to it, as far as they are missing. */
    fun missingPermissions(): List<String> = buildList {
        add(Manifest.permission.RECORD_AUDIO)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) add(Manifest.permission.POST_NOTIFICATIONS)
    }.filter { !granted(it) }

    private fun granted(permission: String) = context.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED

    /** The user wants the microphone. If it runs and a source has failed, all of it starts again. */
    fun start(): MicStart {
        if (!usable()) return MicStart.NOT_SET_UP
        if (streamers.isNotEmpty() && !stopping && streamers.none { it.error != null }) return MicStart.RUNNING
        if (missingPermissions().isNotEmpty()) {
            waitingForPermission = true
            return MicStart.NEEDS_PERMISSION
        }
        return begin(automatic = false)
    }

    /** Call when the user has answered. Only the microphone itself is needed; the notification can stay hidden. */
    fun permissionsAnswered(): MicStart {
        val wanted = waitingForPermission
        waitingForPermission = false
        if (!granted(Manifest.permission.RECORD_AUDIO)) {
            publish()
            return MicStart.REFUSED
        }
        if (!usable()) return MicStart.NOT_SET_UP
        return if (wanted) begin(automatic = false) else autoStart()
    }

    /** Call when the app opens. Starts the microphone if it was on when the user last decided. Never asks for anything. */
    fun autoStart(): MicStart = when {
        !prefs.getBoolean(StreamService.PREF_VOICE_ENABLED, true) -> MicStart.DISABLED
        streamers.isNotEmpty() -> MicStart.RUNNING
        !usable() -> MicStart.NOT_SET_UP
        !granted(Manifest.permission.RECORD_AUDIO) -> MicStart.NEEDS_PERMISSION
        else -> begin(automatic = true)
    }

    private fun begin(automatic: Boolean): MicStart {
        if (streamers.isNotEmpty()) {
            // The service keeps the sources it has, failed ones too. So it has to end first.
            restart = true
            if (!stopping) end()
        } else launch(automatic)
        publish()
        return MicStart.STARTED
    }

    private fun launch(automatic: Boolean) {
        stopping = false
        restart = false
        launchedAt = SystemClock.elapsedRealtime()
        forget()
        context.startForegroundService(command(StreamService.ACTION_START)
            .putExtra(StreamService.EXTRA_AUTOMATIC, automatic)
            .putExtra(StreamService.EXTRA_HOST, host)
            .putExtra(StreamService.EXTRA_PORT, port)
            .putExtra(StreamService.EXTRA_TOKEN, token)
            .putExtra(StreamService.EXTRA_PIN, pin))
    }

    /** Also keeps it from starting by itself the next time. */
    fun stop() {
        restart = false
        waitingForPermission = false
        end()
        publish()
    }

    private fun end() {
        prefs.edit().putBoolean(StreamService.PREF_VOICE_ENABLED, false).apply()
        launchedAt = null
        stopping = true
        context.startService(command(StreamService.ACTION_STOP))
        forget()
    }

    private fun command(action: String) = Intent(context, StreamService::class.java).setAction(action)

    /** The service starts and stops a moment after it was told to. Catches up with it. */
    private fun settle() {
        val now = SystemClock.elapsedRealtime()
        if (streamers.isNotEmpty() || now - (launchedAt ?: now) > LAUNCH_MS) launchedAt = null
        if (stopping && streamers.isEmpty()) {
            stopping = false
            if (restart) launch(automatic = false)
        }
        if (sourcesWaiting) applySources()
    }

    // ---------------------------------------------------------- mute and sources

    val muted get() = prefs.getBoolean("muted", false)

    /** Muted, the phone goes on sending, but only silence. Also counts for the next start. */
    fun setMuted(muted: Boolean) {
        prefs.edit().putBoolean("muted", muted).apply()
        streamers.forEach { it.muted = muted }
        publish()
    }

    fun toggleMute() = setMuted(!muted)

    /** Switches one source on or off, also while the microphone runs. The others go on without a gap. */
    fun setSource(id: Int, on: Boolean): SourceChange {
        val selected = selectedSources(prefs)
        if (id !in Streamer.SOURCES.indices || on == id in selected) return SourceChange.OK
        val next = if (on) selected + id else selected - id
        if (next.isEmpty()) return SourceChange.LAST_ONE
        if (port + routes(next).values.max() > 65535) return SourceChange.NO_PORT
        prefs.edit().putString("sources_v2", next.joinToString(","))
            // Version 1 knew one source or all.
            .putInt("source_choice", if (next.size == 1) next.first() + 1 else 0).apply()
        if (streamers.isNotEmpty() && !stopping) applySources()
        publish()
        return SourceChange.OK
    }

    private var sourcesWaiting = false
    private var sourcesSince = 0L

    /**
     * The service compares its first source with the base port to tell a change of sources from a
     * new start. A source that has just become the first is still on its way there, so wait for it.
     * Otherwise all sources would start again and lose their history.
     */
    private fun applySources() {
        val now = SystemClock.elapsedRealtime()
        if (!sourcesWaiting) sourcesSince = now
        val first = streamers.firstOrNull()
        sourcesWaiting = first != null && !stopping && first.port != port && first.error == null && now - sourcesSince < ROUTE_MS
        if (sourcesWaiting || first == null || stopping || !usable()) return
        forget()
        context.startForegroundService(command(StreamService.ACTION_START)
            .putExtra(StreamService.EXTRA_HOST, host)
            .putExtra(StreamService.EXTRA_PORT, port)
            .putExtra(StreamService.EXTRA_TOKEN, token)
            .putExtra(StreamService.EXTRA_PIN, pin))
    }

    // ------------------------------------------------------------- the computer

    /** Call after the active computer, its name or its connection fields changed. The microphone must be off. */
    fun computerChanged() {
        forget()
        pc = null
        check()
    }

    /** Ask the computer now. The answer comes with a later snapshot. */
    fun check() {
        asked = true
        if (resumed) tick.run()
    }

    private val host get() = prefs.getString("host", "").orEmpty().trim()
    private val port get() = prefs.getInt("port", 47225)
    private val token get() = prefs.getString("token", "").orEmpty()
    private val pin get() = runCatching { PinnedTls.normalizePin(prefs.getString("server_pin", "").orEmpty()) }.getOrNull()
    private val paired get() = host.isNotEmpty() && pin != null && port in 1..65535 - routes(selectedSources(prefs)).values.max()
    private val tokenValid get() = token.toByteArray(Charsets.UTF_8).size in 1..32
    private fun usable() = paired && tokenValid

    /** What the computer said about the last capture says nothing about the next one. */
    private fun forget() {
        generation++
        running = null
        results = emptyList()
        lost = emptyMap()
        checkedAt = null
        nextCheck = 0
    }

    private fun poll() {
        val now = SystemClock.elapsedRealtime()
        val capture = streamers
        if (!resumed || running == generation || stopping || launchedAt != null) return
        if (!asked && (now < nextCheck || capture.isEmpty() && !watching)) return
        // Only a source that has sent something can be recognized on the other side.
        if (capture.any { it.error == null && it.lastSequence == null }) return
        asked = false
        nextCheck = now + CHECK_MS
        val targets = when {
            capture.isNotEmpty() -> capture.map { Doctor.Target(it.name, it.host, it.port, it.token, it.pin, it.udpPort, it.lastSequence, it.error) }
            usable() -> listOf(Doctor.Target(Streamer.shortName(0), host, port, token, pin!!))
            else -> return
        }
        val mine = generation
        running = mine
        Thread({
            val pool = Executors.newFixedThreadPool(targets.size.coerceIn(1, 5))
            val answers = try {
                pool.invokeAll(targets.mapIndexed { index, target ->
                    Callable {
                        Doctor.check(target).also { answer ->
                            // The base port decides whether this phone is still welcome. Tell that to its capture at once.
                            if (index == 0 && capture.isNotEmpty()) handler.post {
                                capture.first().access.observe(answer.accessStatus, SystemClock.elapsedRealtime())
                            }
                        }
                    }
                }).map { it.get() }
            } finally {
                pool.shutdown()
            }
            handler.post { answered(mine, now, capture, answers) }
        }, "voiceportal-doctor").start()
    }

    private fun answered(from: Int, at: Long, capture: List<Streamer>, answers: List<Doctor.Result>) {
        if (from != generation) return
        running = null
        if (capture !== streamers) {
            nextCheck = 0
            return
        }
        results = answers
        checkedAt = at
        lost = capture.mapIndexedNotNull { i, streamer ->
            answers[i].counts?.let { streamer.name to baselines.getOrPut(streamer, ::LossMeter).lost(answers[i].port, it) }
        }.toMap()
        (answers.firstOrNull { it.port == port } ?: answers.first()).pc?.let { pc = it }
        poll()
        publish()
    }

    // ------------------------------------------------------------- the snapshot

    private fun build(): MicSnapshot {
        val capture = if (stopping) emptyList() else streamers
        return micSnapshot(MicFacts(
            computer = Computers(prefs).current,
            basePort = port,
            paired = paired,
            tokenValid = tokenValid,
            permitted = granted(Manifest.permission.RECORD_AUDIO),
            denied = prefs.getBoolean(StreamService.PREF_ACCESS_DENIED, false) || capture.firstOrNull()?.access?.denied == true,
            muted = muted,
            selected = selectedSources(prefs),
            starting = launchedAt != null || restart,
            capture = capture.map {
                Capture(it.sourceId, it.port, it.peakLevel.get(), it.packetsPerSecond, it.uploadKB, it.lastSequence != null, it.error)
            },
            results = results,
            ageMs = checkedAt?.let { SystemClock.elapsedRealtime() - it },
            checking = asked || running == generation,
            lost = lost,
            pc = pc,
        ))
    }

    private fun publish() {
        val next = build()
        if (next == snapshot) return
        snapshot = next
        if (resumed) onChanged?.invoke(next)
    }

    private companion object {
        const val TICK_MS = 500L
        const val CHECK_MS = 5_000L
        const val LAUNCH_MS = 3_000L
        const val ROUTE_MS = 6_000L

        /** Belongs to the capture and not to the screen, so that a rotation does not set the counts to zero. */
        val baselines = WeakHashMap<Streamer, LossMeter>()
    }
}
