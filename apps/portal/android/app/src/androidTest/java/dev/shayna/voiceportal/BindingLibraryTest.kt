package dev.shayna.voiceportal

import android.content.SharedPreferences
import android.test.AndroidTestCase
import org.json.JSONObject

/** Runs against emulator-owned preferences, never the phone's settings or input connection. */
class BindingLibraryTest : AndroidTestCase() {
    private lateinit var preferences: SharedPreferences
    private lateinit var library: BindingLibrary

    override fun setUp() {
        super.setUp()
        preferences = context.getSharedPreferences("binding-library-regression", 0)
        check(preferences.edit().clear().commit())
        library = BindingLibrary(preferences) { Slot("Prefix", listOf(BindingStep.Key(2, 1))) }
    }

    override fun tearDown() {
        preferences.edit().clear().commit()
        super.tearDown()
    }

    fun testNestedReferencesStayLiveAfterPersistence() {
        library.save("leaf", listOf(BindingStep.Key(1, 1, KeyMode.PRESS), BindingStep.Key(1, 0, KeyMode.RELEASE)))
        library.save("outer", listOf(BindingStep.Text("before"), BindingStep.Preset("leaf"), BindingStep.Key(62)))
        val button = listOf(BindingStep.Preset("outer"))
        val reloaded = BindingLibrary(preferences) { Slot("Prefix", listOf(BindingStep.Key(2, 1))) }
        assertEquals(listOf(BindingStep.Text("before"), BindingStep.Key(1, 1, KeyMode.PRESS),
            BindingStep.Key(1, 0, KeyMode.RELEASE), BindingStep.Key(62)), reloaded.expand(button))
        library.save("leaf", listOf(BindingStep.Key(26)))
        assertEquals(listOf(BindingStep.Text("before"), BindingStep.Key(26), BindingStep.Key(62)),
            reloaded.expand(button))
    }

    fun testIndirectCycleReplacementLeavesSavedDefinitionIntact() {
        library.save("leaf", listOf(BindingStep.Key(1)))
        library.save("outer", listOf(BindingStep.Preset("leaf")))
        try {
            library.save("leaf", listOf(BindingStep.Preset("outer")))
            fail("An indirect cycle was accepted")
        } catch (expected: IllegalArgumentException) {
            assertTrue(expected.message.orEmpty().contains("cycle"))
        }
        assertEquals(listOf(BindingStep.Key(1)), library.expand(listOf(BindingStep.Preset("outer"))))
    }

    fun testMissingReferenceCannotReplaceSavedDefinition() {
        library.save("valid", listOf(BindingStep.Key(1)))
        try {
            library.save("valid", listOf(BindingStep.Key(2), BindingStep.Preset("missing")))
            fail("Missing preset was accepted")
        } catch (expected: IllegalArgumentException) {
            assertTrue(expected.message.orEmpty().contains("Missing preset"))
        }
        assertEquals(listOf(BindingStep.Key(1)), library.expand(listOf(BindingStep.Preset("valid"))))
    }

    fun testLegacyPrefixAndSecondKeyPreserveExecutionOrder() {
        val old = JSONObject().put("label", "old").put("key", 1).put("mods", 4)
            .put("key2", 2).put("mods2", 2).put("pre", true)
        assertEquals(listOf(BindingStep.Key(2, 1), BindingStep.Key(1, 4), BindingStep.Key(2, 2)),
            library.expand(SlotCodec.decode(old).steps))
        old.put("text", "literal")
        assertEquals(listOf(BindingStep.Text("literal")), library.expand(SlotCodec.decode(old).steps))
    }

    fun testTmuxPresetsFollowCurrentPrefixRatherThanSavedCopy() {
        var prefix = Slot("First", listOf(BindingStep.Key(2, 1)))
        val live = BindingLibrary(preferences) { prefix }
        library.save("pane", listOf(BindingStep.Preset("tmux.nextPane")))
        prefix = Slot("Second", listOf(BindingStep.Key(1, 2)))
        assertEquals(listOf(BindingStep.Key(1, 2), BindingStep.Key(15)),
            live.expand(listOf(BindingStep.Preset("pane"))))
    }
}
