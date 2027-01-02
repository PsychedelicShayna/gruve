package dev.shayna.voiceportal

import android.content.SharedPreferences
import android.test.AndroidTestCase

class ComputersTest : AndroidTestCase() {
    private lateinit var prefs: SharedPreferences
    private lateinit var computers: Computers

    override fun setUp() {
        super.setUp()
        prefs = context.getSharedPreferences("computers-test", 0)
        prefs.edit().clear().commit()
        computers = Computers(prefs)
    }

    override fun tearDown() {
        prefs.edit().clear().commit()
        super.tearDown()
    }

    private fun profile(host: String, pin: Char = 'a', token: String = "t") =
        ComputerProfile(host, 47225, token, "$pin".repeat(64), host, 47230, "e".repeat(32))

    /** What [savePair] does to the plain fields. */
    private fun pair(profile: ComputerProfile) = prefs.edit().putString("host", profile.host).putInt("port", profile.port)
        .putString("token", profile.token).putString("server_pin", profile.serverPin).putString("input_host", profile.inputHost)
        .putInt("input_port", profile.inputPort!!).putString("input_token", profile.inputToken)
        .putBoolean(StreamService.PREF_VOICE_ENABLED, false).commit()

    fun testPairingAgainUpdatesTheEntryAndKeepsItsName() {
        pair(profile("desk"))
        assertEquals("desk", computers.adopt())
        assertTrue(computers.rename("desk", "Utopia"))
        pair(profile("laptop", 'b'))
        assertEquals("laptop", computers.adopt())
        pair(profile("DESK", token = "new"))
        assertEquals("Utopia", computers.adopt())
        assertEquals(listOf("Utopia", "laptop"), computers.names)
        assertEquals("Utopia", computers.current)
        assertEquals("new", computers.profile("Utopia")?.token)
        assertEquals("t", computers.profile("laptop")?.token)
        // The same address with another identity is another computer.
        pair(profile("desk", 'c'))
        assertEquals("desk", computers.adopt())
        pair(profile("desk", 'd'))
        assertEquals("desk 2", computers.adopt())
        assertEquals(4, computers.names.size)
    }

    fun testSelectingKeepsTheMicOff() {
        assertTrue(computers.save("one", profile("one")))
        assertTrue(computers.save("two", profile("two", 'b')))
        assertEquals("", computers.current)
        prefs.edit().putBoolean(StreamService.PREF_VOICE_ENABLED, true).putBoolean(StreamService.PREF_ACCESS_DENIED, true).commit()
        computers.select("two")
        assertEquals(profile("two", 'b'), computers.active)
        assertFalse(prefs.getBoolean(StreamService.PREF_VOICE_ENABLED, true))
        assertFalse(prefs.contains(StreamService.PREF_ACCESS_DENIED))
    }

    fun testSavingByHandReplacesInsteadOfAdding() {
        computers.save("one", profile("one")); computers.save("two", profile("two", 'b'))
        computers.select("one")
        prefs.edit().putBoolean(StreamService.PREF_VOICE_ENABLED, true).commit()
        // The same computer under a new name.
        assertTrue(computers.save("Uno", profile("one", token = "x")))
        assertEquals(listOf("Uno", "two"), computers.names)
        assertEquals("Uno", computers.current)
        assertEquals("x", prefs.getString("token", null))
        // The edited entry moved to another address, without remote input.
        assertTrue(computers.save("Uno", ComputerProfile("10.0.0.9", 50000, "x", "a".repeat(64)), replacing = "Uno"))
        assertEquals(listOf("Uno", "two"), computers.names)
        assertEquals("10.0.0.9", prefs.getString("host", null))
        assertFalse(prefs.contains("input_token"))
        assertTrue(prefs.getBoolean(StreamService.PREF_VOICE_ENABLED, false))
        // An entry that is not active changes only itself.
        assertTrue(computers.save("two", profile("two", 'b', "y"), replacing = "two"))
        assertEquals("x", prefs.getString("token", null))
        // Someone who has one computer twice, for two ways to reach it, keeps both.
        prefs.edit().putString("computers_v1", """{"Uno":{"host":"10.0.0.9","port":1,"server_pin":"${"a".repeat(64)}"},"two":{"host":"10.0.0.9","port":2,"server_pin":"${"a".repeat(64)}"}}""").commit()
        assertTrue(computers.save("two", ComputerProfile("10.0.0.9", 3, "z", "a".repeat(64)), replacing = "two"))
        assertEquals(listOf(1, 3), listOf("Uno", "two").map { computers.profile(it)?.port })
        // A name that belongs to another computer is refused, and nothing changes.
        val before = prefs.all
        assertFalse(computers.save("two", profile("three", 'c')))
        assertFalse(computers.save("two", profile("10.0.0.9"), replacing = "Uno"))
        assertFalse(computers.save(" ", profile("three", 'c')))
        assertEquals(before, prefs.all)
    }

    fun testRename() {
        computers.save("one", profile("one")); computers.save("two", profile("two", 'b'))
        computers.select("one")
        assertFalse(computers.rename("one", "two"))
        assertFalse(computers.rename("one", "  "))
        assertFalse(computers.rename("gone", "x"))
        assertTrue(computers.rename("one", "one"))
        assertTrue(computers.rename("one", " Desk "))
        assertEquals("Desk", computers.current)
        assertTrue(computers.rename("two", "Lap"))
        assertEquals("Desk", computers.current)
        assertEquals(listOf("Desk", "Lap"), computers.names)
        assertEquals(profile("one"), computers.profile("Desk"))
    }

    fun testDeletingTheActiveComputerLeavesNothingOfIt() {
        computers.save("one", profile("one")); computers.save("two", profile("two", 'b'))
        computers.select("one")
        computers.delete("two")
        assertEquals("one", computers.current)
        computers.delete("one")
        assertEquals(emptyList<String>(), computers.names)
        assertEquals("", computers.current)
        assertEquals(setOf("computers_v1", StreamService.PREF_VOICE_ENABLED), prefs.all.keys)
        assertFalse(prefs.getBoolean(StreamService.PREF_VOICE_ENABLED, true))
    }

    fun testSyncRepairsAPairingThatWasCutOff() {
        pair(profile("desk")); computers.sync()
        assertEquals(listOf("desk"), computers.names)
        // The fields were written, but the app went away before it saved them under a name.
        pair(profile("laptop", 'b')); computers.sync()
        assertEquals(listOf("desk", "laptop"), computers.names)
        assertEquals("laptop", computers.current)
        assertEquals("a".repeat(64), computers.profile("desk")?.serverPin)
        // A changed token of the active computer is no other computer.
        prefs.edit().putString("token", "new").commit(); computers.sync()
        assertEquals(2, computers.names.size)
        assertEquals("new", computers.profile("laptop")?.token)
    }

    fun testUnreadableListAndTokens() {
        prefs.edit().putString("computers_v1", "[").commit()
        assertEquals(emptyList<String>(), computers.names)
        assertEquals("[", prefs.getString("computers_v1", null))
        assertFalse(profile("desk", token = "secret").toString().contains("secret"))
        assertFalse(profile("desk").toString().contains("eeee"))
    }
}
