package dev.shayna.voiceportal

import android.test.AndroidTestCase

class PairStoreTest : AndroidTestCase() {
    fun testRePairRemovesOldInputAndKeepsMicOff() {
        val prefs = context.getSharedPreferences("pair-store-test", 0)
        try {
            prefs.edit().clear().putBoolean(StreamService.PREF_VOICE_ENABLED, true)
                .putString("other", "keep").putInt("source_choice", 0).commit()
            val both = PairProfile("192.0.2.1", 51001, "a".repeat(64), "fixture", 51006, "e".repeat(32))
            assertTrue(savePair(prefs, both))
            assertEquals(both.host, prefs.getString("input_host", null))
            assertEquals(both.inputToken, prefs.getString("input_token", null))
            assertFalse(prefs.getBoolean(StreamService.PREF_VOICE_ENABLED, true))
            assertEquals(0, prefs.getInt("source_choice", -1))
            val mic = PairProfile("2001:db8::1", 65535, "b".repeat(64), "replacement", null, null)
            assertTrue(savePair(prefs, mic))
            assertEquals(mic.token, prefs.getString("token", null))
            assertEquals(mic.pin, prefs.getString("server_pin", null))
            assertEquals(1, prefs.getInt("source_choice", -1))
            assertFalse(prefs.contains("input_host"))
            assertFalse(prefs.contains("input_port"))
            assertFalse(prefs.contains("input_token"))
            assertEquals("keep", prefs.getString("other", null))
        } finally {
            prefs.edit().clear().commit()
        }
    }
}
