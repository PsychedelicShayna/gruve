package dev.shayna.voiceportal

import android.test.AndroidTestCase

class MicSnapshotTest : AndroidTestCase() {
    private val facts = MicFacts(computer = "Utopia", basePort = 47225, paired = true, tokenValid = true, permitted = true, denied = false,
        muted = false, selected = listOf(0), starting = false, capture = emptyList())
    private val pc = Doctor.Pc("voiceportal", true, true, null, listOf("lights"))
    private val mic = Capture(0, 47225, peak = 32767, packetsPerSecond = 50, kbPerSecond = 98.4)
    private val top = Capture(2, 47227, packetsPerSecond = 50, kbPerSecond = 98.4)

    private fun answer(of: Capture = mic, output: PcOutput? = PcOutput.FLOWING, reader: Boolean? = true, healthy: Boolean = true) =
        Doctor.Result(of.name, of.port, "details", output != null, true, pc, output, healthy, 0, reader)

    private fun failure(why: Doctor.Failure) = Doctor.Result("MIC", 47225, "details", false, false, null, failure = why)

    private fun live(vararg answers: Doctor.Result, change: MicFacts.() -> MicFacts = { this }) =
        micSnapshot(facts.copy(capture = listOf(mic), results = answers.toList(), ageMs = 1_500, pc = pc).change())

    private fun states(snapshot: MicSnapshot) = snapshot.chain.steps.map { it.state }

    fun testOff() {
        val idle = micSnapshot(facts)
        assertFalse(idle.streaming)
        assertEquals("mic off", idle.line)
        assertNull(idle.problem)
        assertNull(idle.hostActions)
        assertNull(idle.checkedSecondsAgo)
        assertEquals(listOf(ChainState.OFF, ChainState.UNKNOWN, ChainState.OFF, ChainState.OFF), states(idle))
        assertEquals(5, idle.sources.size)
        assertEquals(listOf(true, false, false, false, false), idle.sources.map { it.selected })
        val ready = micSnapshot(facts.copy(results = listOf(answer(output = null, reader = null)), ageMs = 0, pc = pc))
        assertEquals(ChainState.WAITING, ready.chain.pc.state)
        assertEquals("Utopia is ready for it.", ready.detail)
        assertEquals(listOf("lights"), ready.hostActions)
    }

    fun testEveryReasonNotToStartHasAFix() {
        fun fix(change: MicFacts.() -> MicFacts) = micSnapshot(facts.change()).problem?.fix
        assertEquals(MicFix.PAIR, fix { copy(paired = false) })
        assertEquals(MicFix.PAIR, fix { copy(tokenValid = false) })
        assertEquals(MicFix.PAIR, fix { copy(denied = true) })
        assertEquals(MicFix.ALLOW_MIC, fix { copy(permitted = false) })
        assertEquals(MicFix.CHECK, fix { copy(results = listOf(failure(Doctor.Failure.UNREACHABLE)), ageMs = 0) })
        // What was wrong some time ago need not be wrong now.
        assertNull(fix { copy(results = listOf(failure(Doctor.Failure.UNREACHABLE)), ageMs = HEALTH_FRESH_MS + 1) })
        assertFalse(micSnapshot(facts.copy(paired = false)).configured)
    }

    fun testLive() {
        val live = live(answer()) { copy(lost = mapOf("MIC" to LostPackets(1, 2, 3))) }
        assertEquals(MicState.LIVE, live.state)
        assertEquals("mic live · 98 kB/s", live.line)
        assertEquals("An app on Utopia is listening.", live.detail)
        assertNull(live.problem)
        assertEquals(List(4) { ChainState.ON }, states(live))
        assertEquals(1, live.checkedSecondsAgo)
        assertEquals(LostPackets(1, 2, 3), live.lost)
        val source = live.sources[0]
        assertTrue(source.running && source.arrives == true && source.read == true)
        assertEquals("Bottom mic, raw", source.name)
        assertEquals("voiceportal", source.pcSource)
        assertEquals(1f, source.peak)
        assertNull(live.sources[1].port)
    }

    fun testNobodyListensIsNotAProblem() {
        val waiting = live(answer(output = PcOutput.WAITING, reader = false))
        assertEquals("mic live · 98 kB/s", waiting.line)
        assertNull(waiting.problem)
        assertEquals(listOf(ChainState.ON, ChainState.ON, ChainState.WAITING, ChainState.WAITING), states(waiting))
    }

    fun testMutedStillShowsWhetherItArrives() {
        val muted = live(answer()) { copy(muted = true) }
        assertEquals(MicState.MUTED, muted.state)
        assertEquals("muted", muted.line)
        assertEquals("sending silence", muted.chain.phone.text)
        assertEquals(ChainState.ON, muted.chain.pc.state)
        // Off is off, muted or not.
        assertEquals("mic off", micSnapshot(facts.copy(muted = true)).line)
    }

    fun testSoundThatDoesNotArrive() {
        val lost = live(answer(output = null, reader = null))
        assertEquals("mic not heard · 98 kB/s", lost.line)
        assertTrue("47225" in lost.problem!!.text)
        assertEquals(ChainState.WARN, lost.chain.pc.state)
        assertTrue("Another phone" in live(answer(output = null, reader = null).copy(otherSender = true)).problem!!.text)
        assertEquals("mic not heard · 98 kB/s", live(failure(Doctor.Failure.UNREACHABLE)).line)
        assertEquals(MicFix.PAIR, live(failure(Doctor.Failure.IDENTITY)).problem?.fix)
        assertEquals(MicFix.PAIR, live(failure(Doctor.Failure.REJECTED)).problem?.fix)
        assertEquals(MicFix.CHECK, live(answer(output = null, reader = null, healthy = false)).problem?.fix)
        // Switched off health checks are a choice, not a fault.
        val silent = live(failure(Doctor.Failure.HEALTH_OFF))
        assertNull(silent.problem)
        assertEquals("mic live · 98 kB/s", silent.line)
    }

    fun testNotYetAndNoLongerKnown() {
        val checking = live { copy(ageMs = null, checking = true) }
        assertEquals("mic live · 98 kB/s", checking.line)
        assertEquals("checking", checking.chain.pc.text)
        val stale = live(answer()) { copy(ageMs = HEALTH_FRESH_MS + 1) }
        assertEquals("check too old", stale.chain.pc.text)
        assertEquals(ChainState.UNKNOWN, stale.chain.reader.state)
        // The names of the actions do not go stale like that.
        assertEquals(listOf("lights"), stale.hostActions)
    }

    fun testStarting() {
        assertEquals(MicState.STARTING, micSnapshot(facts.copy(starting = true)).state)
        assertEquals(MicState.STARTING, live { copy(capture = listOf(mic.copy(sending = false)), ageMs = null) }.state)
    }

    fun testOneSourceOfTwoFails() {
        val broken = top.copy(sending = false, error = "capture / encrypted transport: failed to connect to /10.0.0.1 (port 47227)")
        val partial = live(answer()) { copy(capture = listOf(mic, broken), selected = listOf(0, 2)) }
        assertEquals(MicState.LIVE, partial.state)
        assertEquals(98.4, partial.kbPerSecond, .001)
        assertEquals(MicFix.SOURCES, partial.problem?.fix)
        assertEquals("1 of 2 send", partial.chain.phone.text)
        assertEquals("Utopia has no working input for it", partial.sources[2].error)
        assertFalse(partial.sources[2].running)
        assertEquals("voiceportal-camcorder", partial.sources[2].pcSource)
    }

    fun testAllSourcesFail() {
        val stopped = live { copy(capture = listOf(mic.copy(error = "capture / encrypted transport: AudioRecord failed for source 1"))) }
        assertEquals(MicState.FAILED, stopped.state)
        assertTrue(stopped.streaming)
        assertEquals("mic stopped", stopped.line)
        assertEquals(MicFix.RESTART, stopped.problem?.fix)
        assertEquals(0.0, stopped.kbPerSecond)
        val refused = live { copy(capture = listOf(mic.copy(error = "capture / encrypted transport: Audio key request rejected (2)"))) }
        assertEquals(MicFix.PAIR, refused.problem?.fix)
    }

    fun testTwoSourcesAddUp() {
        val both = live(answer(), answer(top, PcOutput.WAITING, false)) {
            copy(capture = listOf(mic, top), selected = listOf(0, 2), lost = mapOf("MIC" to LostPackets(1, 0, 0), "CAMCORDER" to LostPackets(2, 5, 0)))
        }
        assertEquals("mic live · 197 kB/s", both.line)
        assertEquals(100, both.packetsPerSecond)
        assertEquals(LostPackets(3, 5, 0), both.lost)
        assertEquals(listOf(true, false), listOf(both.sources[0].read, both.sources[2].read))
        assertEquals(ChainState.ON, both.chain.reader.state)
        val half = live(answer(), answer(top, null, null)) { copy(capture = listOf(mic, top)) }
        assertEquals("1 of 2 arrive", half.chain.pc.text)
    }

    fun testLossCountsFromTheFirstAnswer() {
        fun counts(received: Long, dropped: Long) = Doctor.Counts(received, 0, dropped, 0, 0, 0)
        val meter = LossMeter()
        assertEquals(0, meter.lost(47225, counts(1000, 40)).dropped)
        assertEquals(5, meter.lost(47225, counts(1100, 45)).dropped)
        // The receiver was started again.
        assertEquals(2, meter.lost(47225, counts(50, 2)).dropped)
        assertEquals(41, meter.lost(47225, counts(2000, 41)).dropped)
        // The source moved to another one.
        assertEquals(0, meter.lost(47227, counts(3000, 90)).dropped)
    }
}
