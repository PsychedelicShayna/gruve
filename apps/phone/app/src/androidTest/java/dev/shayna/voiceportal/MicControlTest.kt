package dev.shayna.voiceportal

import android.Manifest
import android.content.ComponentName
import android.content.Context
import android.content.ContextWrapper
import android.content.Intent
import android.content.SharedPreferences
import android.content.pm.PackageManager
import android.test.AndroidTestCase

/** Drives [MicControl] with a context that only writes down what the service is told. */
class MicControlTest : AndroidTestCase() {
    private class Recorder(base: Context) : ContextWrapper(base) {
        val commands = mutableListOf<String?>()
        var denied = emptySet<String>()
        override fun getApplicationContext(): Context = this
        override fun checkSelfPermission(permission: String) = if (permission in denied) PackageManager.PERMISSION_DENIED else PackageManager.PERMISSION_GRANTED
        override fun startForegroundService(service: Intent): ComponentName? = null.also { commands += service.action }
        override fun startService(service: Intent): ComponentName? = null.also { commands += service.action }
    }

    private lateinit var prefs: SharedPreferences
    private lateinit var service: Recorder
    private lateinit var mic: MicControl

    override fun setUp() {
        super.setUp()
        prefs = context.getSharedPreferences("mic-test", 0)
        prefs.edit().clear().putString("host", "127.0.0.1").putInt("port", 9).putString("token", "t".repeat(32))
            .putString("server_pin", "a".repeat(64)).putString("sources_v2", "0").commit()
        service = Recorder(context)
        capture()
        mic = MicControl(service, prefs)
    }

    override fun tearDown() {
        capture()
        prefs.edit().clear().commit()
        super.tearDown()
    }

    /** Stands in for the service, which alone can set this. */
    private fun capture(vararg streamers: Streamer) =
        StreamService::class.java.getDeclaredField("streamers").apply { isAccessible = true }.set(null, streamers.toList())

    private fun streamer(id: Int = 0, port: Int = 9) =
        Streamer("127.0.0.1", port, "t".repeat(32), "a".repeat(64), Streamer.SOURCES[id].second, Streamer.SOURCES[id].first)

    private fun failed(id: Int = 0) = streamer(id).also {
        Streamer::class.java.getDeclaredField("error").apply { isAccessible = true }.set(it, "capture / encrypted transport: broken pipe")
    }

    /** One look at the service, as it otherwise happens twice a second. */
    private fun look() { mic.resume(); mic.pause() }

    private fun told(vararg commands: String) {
        assertEquals(commands.toList(), service.commands)
        service.commands.clear()
    }

    fun testStart() {
        assertEquals(MicStart.STARTED, mic.start())
        told(StreamService.ACTION_START)
        assertEquals(MicState.STARTING, mic.snapshot.state)
        capture(streamer())
        look()
        assertEquals(MicStart.RUNNING, mic.start())
        told()
    }

    fun testStartNeedsAComputer() {
        prefs.edit().putString("server_pin", "").commit()
        assertEquals(MicStart.NOT_SET_UP, mic.start())
        assertEquals(MicStart.NOT_SET_UP, mic.autoStart())
        prefs.edit().putString("server_pin", "a".repeat(64)).putString("token", "t".repeat(33)).commit()
        assertEquals(MicStart.NOT_SET_UP, mic.start())
        told()
    }

    fun testPermission() {
        service.denied = setOf(Manifest.permission.RECORD_AUDIO)
        assertEquals(MicStart.NEEDS_PERMISSION, mic.autoStart())
        assertEquals(MicStart.NEEDS_PERMISSION, mic.start())
        assertEquals(listOf(Manifest.permission.RECORD_AUDIO), mic.missingPermissions())
        assertEquals(MicStart.REFUSED, mic.permissionsAnswered())
        assertEquals(MicFix.ALLOW_MIC, mic.snapshot.problem?.fix)
        told()
        // Started although it was switched off before: the user has just asked for it.
        prefs.edit().putBoolean(StreamService.PREF_VOICE_ENABLED, false).commit()
        assertEquals(MicStart.NEEDS_PERMISSION, mic.start())
        service.denied = emptySet()
        assertEquals(MicStart.STARTED, mic.permissionsAnswered())
        told(StreamService.ACTION_START)
    }

    fun testStartsByItselfOnlyIfItWasOn() {
        assertEquals(MicStart.STARTED, mic.autoStart())
        told(StreamService.ACTION_START)
        capture(streamer())
        look()
        assertEquals(MicStart.RUNNING, mic.autoStart())
        mic.stop()
        capture()
        assertEquals(MicStart.DISABLED, mic.autoStart())
        told(StreamService.ACTION_STOP)
    }

    fun testStopShowsAtOnce() {
        capture(streamer())
        look()
        assertTrue(mic.snapshot.streaming)
        mic.stop()
        // The service needs a moment to end.
        assertEquals(1, mic.streamers.size)
        assertFalse(mic.snapshot.streaming)
        assertFalse(prefs.getBoolean(StreamService.PREF_VOICE_ENABLED, true))
    }

    fun testStartDuringAStopWaitsForIt() {
        capture(streamer())
        look()
        mic.stop()
        assertEquals(MicStart.STARTED, mic.start())
        look()
        told(StreamService.ACTION_STOP)
        assertEquals(MicState.STARTING, mic.snapshot.state)
        capture()
        look()
        told(StreamService.ACTION_START)
    }

    fun testAFailedMicrophoneStartsAgain() {
        capture(failed())
        look()
        assertEquals(MicState.FAILED, mic.snapshot.state)
        assertEquals(MicStart.STARTED, mic.start())
        told(StreamService.ACTION_STOP)
        capture()
        look()
        told(StreamService.ACTION_START)
    }

    fun testMute() {
        val running = streamer()
        capture(running)
        look()
        mic.toggleMute()
        assertTrue(running.muted && mic.muted && mic.snapshot.muted)
        mic.toggleMute()
        assertFalse(running.muted || mic.muted || mic.snapshot.muted)
        told()
    }

    fun testOneSourceStaysOn() {
        assertEquals(SourceChange.LAST_ONE, mic.setSource(0, false))
        assertEquals(listOf(0), selectedSources(prefs))
        assertEquals(SourceChange.OK, mic.setSource(3, true))
        assertEquals(listOf(0, 3), selectedSources(prefs))
        assertEquals(SourceChange.OK, mic.setSource(0, false))
        assertEquals(listOf(3), selectedSources(prefs))
        assertEquals(4, prefs.getInt("source_choice", 0))
        assertEquals(listOf(false, false, false, true, false), mic.snapshot.sources.map { it.selected })
        // Nothing runs, so there is nothing to tell the service.
        told()
        prefs.edit().putInt("port", 65535).commit()
        assertEquals(SourceChange.NO_PORT, mic.setSource(1, true))
    }

    fun testSourcesChangeWhileItRuns() {
        capture(streamer())
        look()
        mic.setSource(2, true)
        told(StreamService.ACTION_START)
        // Source 2 has just become the first and has not arrived at the base port yet.
        capture(streamer(2, 11))
        mic.setSource(4, true)
        look()
        told()
        capture(streamer(2))
        look()
        told(StreamService.ACTION_START)
    }

    fun testChangingTheComputerForgetsWhatTheOldOneSaid() {
        mic.computerChanged()
        assertNull(mic.snapshot.hostActions)
        assertNull(mic.snapshot.checkedSecondsAgo)
    }
}
