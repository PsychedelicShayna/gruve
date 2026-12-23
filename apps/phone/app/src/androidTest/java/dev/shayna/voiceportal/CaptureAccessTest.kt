package dev.shayna.voiceportal

import android.test.AndroidTestCase

class CaptureAccessTest : AndroidTestCase() {
    fun testOnlyExplicitDenialStopsCurrentCapture() {
        val current = CaptureAccess(0, individual = true)
        for (status in listOf(null, 0, 1, 3, 6, 7)) {
            current.observe(status, 2000)
            assertFalse(current.denied)
        }
        current.observe(2, 3000)
        current.observe(0, 3001)
        assertTrue(current.denied)
        assertFalse(current.beginProbe(60000))
        assertFalse(CaptureAccess(3001, individual = true).denied)
    }

    fun testLateBaseReplyBelongsOnlyToItsOriginalCapture() {
        val original = CaptureAccess(0, individual = true)
        val pending = original::observe
        val replacement = CaptureAccess(1000, individual = true)
        pending(2, 1500)
        assertTrue(original.denied)
        assertFalse(replacement.denied)
    }

    fun testSharedProfilesKeepExistingCapturePolicy() {
        val access = CaptureAccess(0, individual = isPhoneToken("shared-fixture"))
        access.observe(2, 100)
        assertFalse(access.denied)
        assertFalse(access.beginProbe(20000))
    }

    fun testNoDuplicateChecksWhileForegroundOrPending() {
        val access = CaptureAccess(0, individual = true)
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
