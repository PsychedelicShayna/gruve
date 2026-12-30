package dev.shayna.voiceportal.ui

import android.test.AndroidTestCase
import dev.shayna.voiceportal.Capture
import dev.shayna.voiceportal.Doctor
import dev.shayna.voiceportal.LostPackets
import dev.shayna.voiceportal.MicFacts
import dev.shayna.voiceportal.PcOutput
import dev.shayna.voiceportal.micSnapshot

class MicWordsTest : AndroidTestCase() {
    private val pc = Doctor.Pc("voiceportal", true, true, null)
    private val bottom = Capture(0, 47225, peak = 8192, packetsPerSecond = 50, kbPerSecond = 98.4)
    private val top = Capture(2, 47227, packetsPerSecond = 50, kbPerSecond = 98.4)
    private val off = MicFacts(computer = "Utopia", basePort = 47225, paired = true, tokenValid = true, permitted = true, denied = false,
        muted = false, selected = listOf(0), starting = false, capture = emptyList())

    private fun answer(of: Capture, arrives: Boolean = true) = Doctor.Result(of.name, of.port, "", arrives, true, pc,
        if (arrives) PcOutput.FLOWING else null, true, 0, if (arrives) true else null)

    private fun live(change: MicFacts.() -> MicFacts = { this }) = micSnapshot(off.copy(capture = listOf(bottom), results = listOf(answer(bottom)),
        ageMs = 3_400, pc = pc, lost = mapOf("MIC" to LostPackets(1, 2, 3))).change())

    fun testTheMuteKeySaysWhatIsSent() {
        assertEquals(MicKey("Mute", "mic is live", Look.ARMED), micMuteKey(live()))
        assertEquals(MicKey("Unmute", "sending silence", Look.WARNING), micMuteKey(live { copy(muted = true) }))
        // It never becomes a start key, because it may be tapped without looking.
        assertEquals(MicKey("Mute", "mic is off", Look.NORMAL), micMuteKey(micSnapshot(off)))
        assertEquals(MicKey("Unmute", "mic is off, starts muted", Look.WARNING), micMuteKey(micSnapshot(off.copy(muted = true))))
        val failed = live { copy(capture = listOf(bottom.copy(error = "gone"))) }
        assertEquals(Look.DANGER, micMuteKey(failed).look)
    }

    fun testNumbers() {
        assertEquals(MicStats("98 kB/s · 50 packets/s", "checked 3 s ago", "1 dropped · 2 late · 3 rejected"), micStats(live()))
        assertEquals("98 kB/s of silence · 50 packets/s", micStats(live { copy(muted = true) }).rate)
        assertEquals("losses not known yet", micStats(live { copy(lost = emptyMap()) }).lost)
        assertEquals(MicStats("Nothing is sent.", "not checked", ""), micStats(micSnapshot(off)))
        assertEquals("checking…", micStats(micSnapshot(off.copy(checking = true))).age)
        assertEquals("checked just now", micStats(live { copy(ageMs = 1_900) }).age)
        assertEquals("checked 2 min ago", micStats(live { copy(ageMs = 150_000) }).age)
    }

    fun testCheckKey() {
        assertEquals(MicKey("Check PC", "receiving", Look.NORMAL), micCheckKey(live(), asked = false))
        assertEquals("asking Utopia…", micCheckKey(live(), asked = true).sub)
        assertEquals("not checked yet", micCheckKey(micSnapshot(off), asked = false).sub)
        val silent = live { copy(results = listOf(answer(bottom, arrives = false))) }
        assertEquals(MicKey("Check PC", "nothing arrives", Look.WARNING), micCheckKey(silent, asked = false))
    }

    fun testSources() {
        val two = live { copy(selected = listOf(0, 2), capture = listOf(bottom, top), results = listOf(answer(bottom), answer(top, arrives = false))) }
        assertEquals(listOf(Look.ARMED, Look.NORMAL, Look.WARNING, Look.NORMAL, Look.NORMAL), two.sources.map { micSourceKey(it).look })
        // Two sources use the same microphone, so the first word alone would not tell them apart.
        assertEquals(5, two.sources.map { micSourceKey(it).run { label to sub } }.toSet().size)
        assertEquals("goes to voiceportal · port 47225 · 98 kB/s · 50 packets/s · loudness 25% · arrives · an app reads it · 1 dropped · 2 late · 3 rejected",
            micSourceLine(two.sources[0]))
        assertEquals("Off.", micSourceLine(two.sources[1]))
        assertEquals("Starts with the microphone.", micSourceLine(micSnapshot(off).sources[0]))
        val broken = live { copy(selected = listOf(0, 2), capture = listOf(bottom, top.copy(error = "AudioRecord failed for source 5"))) }
        assertEquals(Look.DANGER, micSourceKey(broken.sources[2]).look)
        assertTrue(micSourceLine(broken.sources[2]).startsWith("Stopped: "))
    }
}
