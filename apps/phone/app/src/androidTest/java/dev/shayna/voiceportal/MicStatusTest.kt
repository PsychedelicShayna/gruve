package dev.shayna.voiceportal

import android.test.AndroidTestCase

class MicStatusTest : AndroidTestCase() {
    fun testIdleHealthNeedsFreshAudioEvidence() {
        assertEquals("PC not checked", idleHealth(null, true))
        assertEquals("PC not confirmed", idleHealth(500, null))
        assertEquals("PC audio unavailable", idleHealth(500, false))
        assertEquals("PC ready", idleHealth(10_000, true))
        assertEquals("PC check expired", idleHealth(10_001, true))
    }

    fun testCaptureAndReceiptNeedSeparateEvidence() {
        assertEquals(MicStatus.SETUP, micStatus(false, 0, 0, 0, null, emptyList()))
        assertEquals(MicStatus.OFF, micStatus(true, 0, 0, 0, 200, listOf(null)))
        assertEquals(MicStatus.STARTING, micStatus(true, 1, 0, 0, null, emptyList()))
        assertEquals(MicStatus.CHECKING, micStatus(true, 1, 0, 1, null, emptyList()))
        assertEquals(MicStatus.UNCONFIRMED, micStatus(true, 1, 0, 1, 200, listOf(null)))
        val flowing = listOf(PcOutput.FLOWING)
        assertEquals(MicStatus.LIVE, micStatus(true, 1, 0, 1, 10_000, flowing))
        assertEquals(MicStatus.STALE, micStatus(true, 1, 0, 1, 10_001, flowing))
        assertEquals(MicStatus.SOME, micStatus(true, 2, 0, 2, 200, flowing))
        assertEquals(MicStatus.BLOCKED, micStatus(true, 2, 0, 2, 200, flowing + PcOutput.BLOCKED))
        assertEquals(MicStatus.FAILED, micStatus(true, 1, 1, 1, 200, flowing))
        assertEquals(MicStatus.PARTIAL, micStatus(true, 2, 1, 1, 200, flowing))
        assertEquals(MicStatus.SOME, micStatus(true, 2, 0, 2, 200, flowing + listOf(null)))
    }

    fun testOutputNeedsBothReadyStateAndNewWrites() {
        fun status(state: String, advanced: Boolean) =
            micStatus(true, 1, 0, 1, 200, listOf(PcOutput.from(state, advanced)))
        assertEquals(MicStatus.WAITING, status("no_consumer", true))
        assertEquals(MicStatus.BLOCKED, status("backpressured", true))
        assertEquals(MicStatus.RECEIVED, status("ready", false))
        assertEquals(MicStatus.RECEIVED, status("unknown", true))
        assertEquals(MicStatus.LIVE, status("ready", true))
        assertEquals(MicStatus.LIVE, micStatus(true, 2, 0, 2, 200, listOf(PcOutput.WAITING, PcOutput.FLOWING)))
    }
}
