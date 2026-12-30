package dev.shayna.voiceportal

import android.test.AndroidTestCase
import org.json.JSONObject

class SlotCodecTest : AndroidTestCase() {
    private fun roundTrip(slot: Slot) = SlotCodec.decode(JSONObject(SlotCodec.encode(slot).toString()))

    fun testEveryPhoneActionSurvivesStorage() {
        for (step in BindingStep.Local.entries + BindingStep.Keyboard) {
            val slot = Slot("x", listOf(step, BindingStep.Key(62)))
            assertEquals(slot, roundTrip(slot))
            assertNotNull(PhoneAction.of(step))
        }
        for (action in PhoneAction.entries) assertEquals(action, PhoneAction.of(action.step))
    }

    fun testNamesOfVersion14KeepTheirMeaning() {
        val expected = mapOf("AUX" to PhoneAction.OPEN_AUX, "PANEL" to PhoneAction.TOGGLE_DECK,
            "MENU" to PhoneAction.OPEN_MORE, "MUTE" to PhoneAction.TOGGLE_MUTE, "TYPE" to PhoneAction.SHOW_KEYBOARD)
        for ((name, action) in expected) {
            val slot = SlotCodec.decode(JSONObject("""{"label":"x","steps":[{"type":"local","name":"$name"}]}"""))
            assertEquals(action, PhoneAction.of(slot.steps.single()))
        }
    }

    /** One button from a newer version must neither discard its layout nor lose its own meaning. */
    fun testUnknownStepsStayInPlaceAndSurviveSaving() {
        val raw = """{"label":"New","steps":[{"type":"key","key":63},{"type":"local","name":"HOLOGRAM"},{"type":"warp","factor":9}]}"""
        val slot = SlotCodec.decode(JSONObject(raw))
        assertEquals("New", slot.label)
        assertEquals(BindingStep.Key(63), slot.steps[0])
        assertTrue(slot.steps[1] is BindingStep.Unknown && slot.steps[2] is BindingStep.Unknown)
        assertEquals(slot, roundTrip(slot))
        val stored = SlotCodec.encode(slot).getJSONArray("steps")
        assertEquals("HOLOGRAM", stored.getJSONObject(1).getString("name"))
        assertEquals(9, stored.getJSONObject(2).getInt("factor"))
        val pad = listOf(PadButton(1, 0f, 0f, .2f, .2f, slot), PadButton(2, .5f, .5f, .2f, .2f, Slot("Esc", listOf(BindingStep.Key(63)))))
        assertEquals(pad, PadButtonLayout.decode(PadButtonLayout.encode(pad)))
    }

    fun testImpossibleValuesAreStillErrors() {
        for (step in listOf("""{"type":"key","key":9999}""", """{"type":"pointer","button":7}""", """{"type":"modifier","mask":0}""")) {
            try {
                SlotCodec.decode(JSONObject("""{"label":"x","steps":[$step]}"""))
                fail("Accepted $step")
            } catch (_: IllegalArgumentException) {}
        }
    }

    fun testFlatFormatStillDecodes() {
        fun steps(raw: String) = SlotCodec.decode(JSONObject(raw)).steps
        assertEquals(listOf(BindingStep.Key(3, 1)), steps("""{"label":"C+C","key":3,"mods":1}"""))
        assertEquals(listOf(BindingStep.Modifier(8)), steps("""{"label":"Super","key":-8}"""))
        assertEquals(listOf(BindingStep.Pointer(3)), steps("""{"label":"R","key":-103}"""))
        assertEquals(listOf(BindingStep.Keyboard), steps("""{"label":"K","key":-200}"""))
        assertEquals(listOf(BindingStep.Preset("tmux.prefix"), BindingStep.Key(14)), steps("""{"label":"W","key":14,"pre":true}"""))
    }
}
