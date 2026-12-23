package dev.shayna.voiceportal

import android.test.AndroidTestCase

class PairStoreTest : AndroidTestCase() {
    fun testPhoneIdMatchesPCAndIgnoresSharedTokens() {
        val fixture = "vp1_" + ('a'..'z').joinToString("") + "01"
        assertEquals("e5d551ce18b903a5", pairedPhoneId(fixture))
        assertNull(pairedPhoneId("a".repeat(32)))
        assertNull(pairedPhoneId(fixture.dropLast(1)))
        assertNull(pairedPhoneId(fixture.dropLast(1) + "/"))
        assertNotNull(pairedPhoneId("vp1_" + "-_".repeat(14)))
    }

    fun testRePairRemovesOldInputAndKeepsMicOff() {
        val prefs = context.getSharedPreferences("pair-store-test", 0)
        try {
            prefs.edit().clear().putBoolean(StreamService.PREF_VOICE_ENABLED, true)
                .putString("other", "keep").putInt("source_choice", 0).commit()
            val both = PairProfile("192.0.2.1", 51001, "a".repeat(64), "vp1_" + "Z".repeat(28), 51006, "e".repeat(32))
            assertTrue(savePair(prefs, both))
            assertEquals(pairedPhoneId(both.token), prefs.savedPhoneId())
            assertEquals(both.host, prefs.getString("input_host", null))
            assertEquals(both.inputToken, prefs.getString("input_token", null))
            assertFalse(prefs.getBoolean(StreamService.PREF_VOICE_ENABLED, true))
            assertEquals(0, prefs.getInt("source_choice", -1))
            val mic = PairProfile("2001:db8::1", 65535, "b".repeat(64), "replacement", null, null)
            assertTrue(savePair(prefs, mic))
            assertNull(prefs.savedPhoneId())
            assertEquals(mic.token, prefs.getString("token", null))
            assertEquals(mic.pin, prefs.getString("server_pin", null))
            assertEquals(1, prefs.getInt("source_choice", -1))
            assertFalse(prefs.contains("input_host"))
            assertFalse(prefs.contains("input_port"))
            assertFalse(prefs.contains("input_token"))
            // A pre-upgrade profile has the issued token alone. Manual edits also use this path.
            prefs.edit().putString("token", both.token).commit()
            assertEquals(pairedPhoneId(both.token), prefs.savedPhoneId())
            prefs.edit().remove("token").commit()
            assertNull(prefs.savedPhoneId())
            assertEquals("keep", prefs.getString("other", null))
        } finally {
            prefs.edit().clear().commit()
        }
    }
}
