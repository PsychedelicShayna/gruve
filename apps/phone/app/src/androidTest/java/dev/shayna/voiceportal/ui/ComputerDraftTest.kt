package dev.shayna.voiceportal.ui

import android.test.AndroidTestCase
import dev.shayna.voiceportal.ComputerProfile
import dev.shayna.voiceportal.ui.ComputerDraft.Place

class ComputerDraftTest : AndroidTestCase() {
    private val pin = "ab".repeat(32)
    private val inputToken = "0123456789abcdef0123456789ABCDEF"
    private val full = ComputerDraft("desk", " desk.example ", "47225", "secret", "sha256:${pin.uppercase()}", "desk.example", "47230", inputToken)

    private fun ComputerDraft.profile(sources: Int = 1) = (check(sources, emptying = false) as ComputerDraft.Checked.Good).profile
    private fun ComputerDraft.wrong(sources: Int = 1, emptying: Boolean = false) = (check(sources, emptying) as? ComputerDraft.Checked.Bad)?.place

    fun testAGoodFormBecomesAProfile() {
        assertEquals(ComputerProfile("desk.example", 47225, "secret", pin, "desk.example", 47230, inputToken), full.profile())
        // One of the two is enough.
        assertEquals("", full.copy(inputToken = "").profile().inputToken)
        assertEquals("", full.copy(token = "").profile().token)
    }

    fun testEveryFieldIsChecked() {
        assertEquals(Place.HOST, full.copy(host = "  ").wrong())
        for (port in listOf("", "0", "65536", "x")) assertEquals(Place.PORT, full.copy(port = port).wrong())
        assertEquals(Place.TOKEN, full.copy(token = "   ").wrong())
        assertEquals(Place.TOKEN, full.copy(token = "ä".repeat(17)).wrong())
        assertNull(full.copy(token = "ä".repeat(16)).wrong())
        assertEquals(Place.PIN, full.copy(pin = "").wrong())
        assertEquals(Place.PIN, full.copy(pin = "zz".repeat(32)).wrong())
        assertEquals(Place.INPUT_HOST, full.copy(inputHost = "").wrong())
        assertEquals(Place.INPUT_PORT, full.copy(inputPort = "99999").wrong())
        assertEquals(Place.INPUT_TOKEN, full.copy(inputToken = "short").wrong())
        assertEquals(Place.INPUT_TOKEN, full.copy(inputToken = " ").wrong())
        // The input fields do not matter as long as input is not used.
        assertNull(full.copy(inputHost = "", inputPort = "", inputToken = "").wrong())
        assertNull(full.copy(inputPort = "", inputToken = "").profile().inputPort)
    }

    fun testTheTokensHaveToDiffer() {
        assertEquals(Place.INPUT_TOKEN, full.copy(token = inputToken).wrong())
    }

    fun testSeveralSourcesNeedPortsAboveTheFirst() {
        assertNull(full.copy(port = "65531").wrong(sources = 2))
        assertEquals(Place.PORT, full.copy(port = "65532").wrong(sources = 2))
        assertNull(full.copy(port = "65532").wrong(sources = 1))
        // Without a microphone token no source is sent.
        assertNull(full.copy(port = "65532", token = "").wrong(sources = 2))
    }

    fun testOnlyASavedComputerMayLoseBothTokens() {
        val empty = full.copy(token = "", inputToken = "")
        assertEquals(Place.TOKEN, empty.wrong())
        assertNull(empty.wrong(emptying = true))
        assertNull(empty.copy(pin = "").wrong(emptying = true))
        assertEquals(Place.PIN, empty.copy(pin = "12").wrong(emptying = true))
    }

    fun testAnOldProfileUsesItsOneAddressForBoth() {
        val old = ComputerDraft.of("desk", ComputerProfile("desk.example", 47225, "secret", pin, inputToken = inputToken))
        assertEquals("desk.example" to "47230", old.inputHost to old.inputPort)
        assertNull(old.wrong())
    }

    fun testItDoesNotPrintTokens() {
        val text = full.toString()
        assertFalse("secret" in text || inputToken in text)
        assertFalse(full.check(1, false).toString().let { "secret" in it || inputToken in it })
    }
}
