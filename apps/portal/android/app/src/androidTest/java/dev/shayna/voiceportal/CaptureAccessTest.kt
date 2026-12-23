package dev.shayna.voiceportal

import android.test.AndroidTestCase

class CaptureAccessTest : AndroidTestCase() {
    fun testOnlyExplicitDenialStopsCurrentCapture() {
        val current = CaptureAccess(0)
        for (status in listOf(null, 0, 1, 3, 6, 7)) {
            current.observe(status, 2000)
            assertFalse(current.denied)
        }
        current.observe(2, 3000)
        current.observe(0, 3001)
        assertTrue(current.denied)
        assertFalse(current.beginProbe(60000))
        assertFalse(CaptureAccess(3001).denied)
    }

    fun testNoDuplicateChecksWhileForegroundOrPending() {
        val access = CaptureAccess(0)
        assertFalse(access.beginProbe(5000))
        access.observe(0, 7000)
        assertFalse(access.beginProbe(16000))
        assertTrue(access.beginProbe(17000))
        assertFalse(access.beginProbe(30000))
        access.endProbe(null, 31000)
        assertTrue(access.beginProbe(33000))
        access.endProbe(2, 34000)
        assertTrue(access.denied)
    }
}
