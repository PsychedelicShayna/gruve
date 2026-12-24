package dev.shayna.voiceportal

import android.test.AndroidTestCase

class RedesignTest : AndroidTestCase() {
    fun testAllKeysReachableAndKeypadDirectionsDistinct() {
        assertEquals(KeyCatalog.keys.map { it.id }.toSet(), KeyRows.sections.values.flatten().flatten().toSet())
        assertEquals(listOf("Up","Left","Right","Down"), listOf(8,4,6,2).map { KeyRows.off[it] })
        for (action in BindingStep.Local.entries) {
            val slot = Slot(action.label, listOf(action))
            assertEquals(slot, SlotCodec.decode(SlotCodec.encode(slot)))
        }
    }

    fun testEveryCombinationAndPrimaryPromotion() {
        for (mask in 1..31) {
            val ids = (0..4).filter { mask and (1 shl it) != 0 }
            val before = routes(ids)
            assertEquals(0, before[ids.first()])
            assertEquals(ids.size, before.values.toSet().size)
            if (ids.size > 1) for (removed in ids) {
                val after = routes(ids - removed, before)
                assertEquals(0, after.values.first())
                for (id in after.keys.drop(1)) assertEquals(before[id], after[id])
                val added = routes(after.keys.toList() + removed, after)
                for (id in after.keys) assertEquals(after[id], added[id])
            }
        }
    }

    fun testProfilesDoNotCarryRemotePermissionToAnotherComputer() {
        val prefs = context.getSharedPreferences("redesign-test", 0)
        prefs.edit().clear().putString("host", "home").putString("input_token", "test")
            .putInt("source_choice", 3).commit()
        val computers = Computers(prefs)
        computers.remember()
        assertEquals(listOf(2), selectedSources(prefs))
        prefs.edit().putString("host", "away").remove("input_token").commit()
        computers.remember("Laptop")
        computers.select("home")
        assertEquals("test", prefs.getString("input_token", ""))
        computers.select("Laptop")
        assertFalse(prefs.contains("input_token"))
        assertFalse(prefs.getBoolean(StreamService.PREF_VOICE_ENABLED, true))
        prefs.edit().clear().commit()
    }

    fun testOldOverlappingLayoutRoundTrip() {
        val slots = listOf(Slot("STT", listOf(BindingStep.Key(49, 8))), Slot("Gruve STT", listOf(BindingStep.Action("stt"))))
        val layout = slots.mapIndexed { i, slot -> PadButton(i + 1L, .25f, .25f, .5f, .5f, slot) }
        assertEquals(layout, PadButtonLayout.decode(PadButtonLayout.encode(layout)))
    }
}
