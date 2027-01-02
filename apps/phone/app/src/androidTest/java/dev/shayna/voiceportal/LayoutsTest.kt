package dev.shayna.voiceportal

import android.content.SharedPreferences
import android.test.AndroidTestCase
import org.json.JSONArray
import org.json.JSONObject

class LayoutsTest : AndroidTestCase() {
    private lateinit var prefs: SharedPreferences

    override fun setUp() {
        super.setUp()
        prefs = context.getSharedPreferences("layouts-test", 0)
        prefs.edit().clear().commit()
    }

    override fun tearDown() {
        prefs.edit().clear().commit()
        super.tearDown()
    }

    private fun key(label: String, id: Int, mods: Int = 0) = Slot(label, listOf(BindingStep.Key(id, mods)))
    private fun json(slots: List<Slot>) = JSONArray().apply { slots.forEach { put(SlotCodec.encode(it)) } }.toString()

    /** Everything that was there before still has the same value. */
    private fun assertUntouched(before: Map<String, *>) {
        val after = prefs.all
        for ((name, value) in before) assertEquals(name, value, after[name])
    }

    /** A phone that ran version 14: some keys changed, some left alone, one Aux place emptied. */
    private val aux = List(16) { key("aux $it", it + 1) }.toMutableList().apply { this[5] = Slot(""); this[6] = Slot("No action") }
    private val macro = Slot("Clear", listOf(BindingStep.Key(12, 1), BindingStep.Text("ls"), BindingStep.Preset("mine")))
    private fun version14() {
        prefs.edit().putInt("layout_version", 2).putString("host", "192.0.2.7").putString("key_slots", json(aux))
            .putString("zone_slots", json(List(5) { key("zone $it", it + 30) }))
            .putString("pane_slots", json(listOf(key("before", 16), Slot("‹Pane›", listOf(BindingStep.Preset("tmux.nextPane"))))))
            .putString("tmux_prefix", json(listOf(key("Ctrl+A", 1, 1))))
            .putString("dock_arrow_up", SlotCodec.encode(key("K", 11)).toString())
            .putString("dock_mod_super", SlotCodec.encode(Slot("Win", listOf(BindingStep.Modifier(8)))).toString())
            .putString("keyboard_panel_v1", JSONObject().put("rows", 2).put("columns", 5)
                .put("slots", JSONArray(json(listOf(macro) + List(11) { key("panel $it", it + 40) }))).toString())
            .putString("binding_library_v1", """[{"name":"mine","binding":{"label":"mine","steps":[{"type":"key","key":9}]}}]""")
            .putBoolean("panel_open", true).commit()
    }

    fun testDeckKeepsEveryKeyOfVersion14() {
        version14()
        val before = prefs.all
        val deck = DeckStore(prefs).load()
        assertEquals(listOf("Ctrl", "Alt", "Shift", "Win"), deck.pinned.map { it?.label })
        assertEquals(listOf("Arrows", "Aux", "Panel", "Panel 2"), deck.pages.map { it.name })

        val dock = deck.pages[0]
        assertEquals(listOf("Ctrl+A", "before", "‹Pane›", null, "←", "↓", "K", "→"), dock.slots.map { it?.label })
        assertEquals(listOf(BindingStep.Preset("tmux.prefix")), dock.slots[0]?.steps)
        assertEquals(key("Ctrl+A", 1, 1), deck.prefix)
        assertEquals("before", deck.previousPane.label)
        assertEquals("‹Pane›", deck.nextPane.label)

        assertEquals(1, deck.auxPage)
        assertEquals(4, deck.pages[1].columns)
        assertEquals(aux.toList().map { it.takeIf { slot -> slot.label.isNotEmpty() } }, deck.pages[1].slots)

        assertEquals(listOf(5, 5), deck.pages.drop(2).map { it.columns })
        assertEquals(listOf(2, 2), deck.pages.drop(2).map { it.rows })
        val panel = deck.pages.drop(2).flatMap { it.slots }.filterNotNull()
        assertEquals(12, panel.size)
        assertEquals(macro, panel[0])

        val library = BindingLibrary(prefs) { DeckStore(prefs).load().prefix }
        assertEquals(listOf(BindingStep.Key(9)), library.expand(listOf(BindingStep.Preset("mine"))))
        assertEquals(listOf(BindingStep.Key(1, 1), BindingStep.Key(15)), library.expand(listOf(BindingStep.Preset("tmux.nextPane"))))
        assertUntouched(before)
    }

    fun testEditingNeverWritesTheOldKeys() {
        version14()
        val before = prefs.all
        val deck = DeckStore(prefs); val pad = PadStore(prefs); val voice = VoiceStore(prefs)
        val library = BindingLibrary(prefs) { deck.load().prefix }
        deck.save(deck.load().run { copy(pages = pages.drop(1).map { it.with(0, null) }) }.withPrefix(key("C-x", 24, 1)))
        pad.save(pad.load().drop(2))
        voice.save(voice.load().copy(phrases = listOf(Phrase("hello"))))
        library.save("new", listOf(BindingStep.Key(4)))
        UiState(prefs).apply { face = FaceId.MIC; detent = Detent.OPEN; page = 2; tapMode = TapMode.TAPDRAG; naturalScroll = false; stripSide = StripSide.LEFT }
        assertUntouched(before)
        val added = prefs.all.keys - before.keys
        assertEquals(setOf("deck_v1", "pad_buttons_v2", "voice_v1", "binding_library_v2", "ui_face", "ui_detent", "ui_page",
            "pointer_tap_mode", "scroll_natural", "strip_side"), added)
        // A change in the old keys has no effect any more.
        prefs.edit().remove("key_slots").remove("pad_buttons_v1").commit()
        assertEquals(deck.load(), DeckStore(prefs).load())
        assertEquals("C-x", DeckStore(prefs).load().prefix.label)
        assertNotNull(library.find("mine"))
        assertNotNull(library.find("new"))
    }

    fun testUnchangedVersion14StillGetsItsKeysAsPages() {
        // What version 14 writes at its first start, and nothing else.
        prefs.edit().putInt("layout_version", 2).commit()
        val deck = DeckStore(prefs).load()
        assertEquals(listOf("Arrows", "Aux", "Panel", "Panel 2"), deck.pages.map { it.name })
        assertEquals("S-Tab", deck.pages[1].slots[0]?.label)
        assertEquals(listOf("/", "|", "−", "Home", "↑", "End"), deck.pages[2].slots.take(6).map { it?.label })
        assertEquals(6, deck.pages[2].columns)
        assertEquals(16, deck.pages.drop(2).sumOf { page -> page.slots.count { it != null } })
    }

    fun testLayoutFromBeforeVersion2IsWorkedOutWithoutWritingIt() {
        // Tab, slot 1, is untouched and becomes the new default. Slot 0 was changed and stays. The
        // changed pad button moves into the last untouched Aux place.
        val old = listOf(key("Esc", 63), key("Tab", 61), key("Enter", 62), key("Bksp", 59), key("C+C", 3, 1), key("C+V", 22, 1),
            key("C+L", 12, 1), key("C+A", 1, 1), key("Delete", 58), key("Space", 60), key("Home", 49), key("End", 50),
            key("Left", 51), key("Up", 53), key("Down", 54), key("Right", 52)).toMutableList()
        old[0] = key("Mine", 7)
        val zones = listOf(key("Esc", 63), Slot("Pane→", listOf(BindingStep.Key(2, 1), BindingStep.Key(15))), key("Mail", 181),
            key("STT", 60, 1), Slot("R-click", listOf(BindingStep.Pointer(3))))
        prefs.edit().putString("key_slots", json(old)).putString("zone_slots", json(zones)).commit()
        val before = prefs.all
        val page = DeckStore(prefs).load().pages[1]
        assertEquals("Mine", page.slots[0]?.label)
        assertEquals("Win‹", page.slots[1]?.label)
        assertEquals(key("Mail", 181), page.slots[15])
        assertEquals(listOf("Esc", "Tab", "STT", "Enter", "R-click"), PadStore(prefs).load().take(5).map { it.slot.label })
        assertUntouched(before)
        assertFalse(prefs.contains("layout_version"))
    }

    fun testFreshInstall() {
        val deck = DeckStore(prefs).load()
        assertEquals(DeckStore(prefs).defaults(), deck)
        assertEquals(listOf("Navigate", "tmux", "Edit", "Symbols"), deck.pages.map { it.name })
        assertEquals(listOf(1, 2, 4, 8), deck.pinned.map { (it!!.steps.single() as BindingStep.Modifier).mask })
        // The labels are the keys they send.
        for (slot in deck.pages[3].slots) {
            val step = slot!!.steps.single() as BindingStep.Key
            assertEquals(slot.label.replace('−', '-'), KeyCatalog.label(step.key))
        }
        val library = BindingLibrary(prefs) { deck.prefix }
        for (slot in deck.pages.flatMap { it.slots }) assertTrue(library.expand(slot!!.steps).isNotEmpty())
        assertEquals(setOf("deck_v1"), prefs.all.keys)
    }

    fun testReboundAuxToggleIsKept() {
        prefs.edit().putInt("layout_version", 2).putString("dock_aux_toggle", SlotCodec.encode(macro).toString()).commit()
        assertEquals(macro, DeckStore(prefs).load().pages[0].slots[3])
    }

    fun testHugePanelIsSplitAndNothingIsLost() {
        for ((rows, columns) in listOf(1 to 1, 9 to 2, 2 to 8, 7 to 40)) {
            prefs.edit().clear().putString("keyboard_panel_v1", JSONObject().put("rows", rows).put("columns", columns)
                .put("slots", JSONArray(json(List(45) { key("$it", it + 1) }))).toString()).commit()
            val pages = DeckStore(prefs).load().pages.drop(2)
            assertEquals(List(45) { "$it" }, pages.flatMap { it.slots }.filterNotNull().map { it.label })
        }
    }

    fun testUnreadableLayoutsShowDefaultsAndStayStored() {
        val broken = mapOf("deck_v1" to """{"pinned":[]}""", "pad_buttons_v2" to "[{", "voice_v1" to "no", "binding_library_v2" to "{}")
        prefs.edit().apply { broken.forEach { (name, value) -> putString(name, value) } }.commit()
        val deck = DeckStore(prefs); val pad = PadStore(prefs); val voice = VoiceStore(prefs)
        repeat(2) {
            assertEquals(deck.defaults(), deck.load())
            assertEquals(pad.defaults(), pad.load())
            assertEquals(voice.defaults(), voice.load())
            assertEquals(3, BindingLibrary(prefs) { deck.load().prefix }.entries().size)
            assertUntouched(broken)
        }
        deck.save(deck.load())
        assertEquals(deck.defaults(), DeckStore(prefs).load())
    }

    fun testPadMovesFromVersion1() {
        val old = listOf(PadButton(3, .1f, .2f, .3f, .15f, macro), PadButton(9, .1f, .2f, .5f, .5f, key("Under", 60)),
            // The old default covered the scroll strip. Version 14 corrected it when it loaded it.
            PadButton(10, .62f, .85f, .35f, .125f, Slot("Keyboard", listOf(BindingStep.Keyboard))))
        prefs.edit().putString(PadButtonLayout.PREF_KEY, PadButtonLayout.encode(old)).putString("zone_slots", json(List(5) { key("zone $it", it + 1) })).commit()
        val before = prefs.all
        val pad = PadStore(prefs)
        assertEquals(old.dropLast(1), pad.load().dropLast(1))
        assertEquals(.26f, pad.load().last().width, 1e-4f)
        pad.save(emptyList())
        assertEquals(emptyList<PadButton>(), PadStore(prefs).load())
        assertUntouched(before)
    }

    fun testPadComesFromTheFirstFiveButtonsIfTheyWereNeverMoved() {
        version14()
        val before = prefs.all
        val pad = PadStore(prefs).load()
        assertEquals(PadButtonLayout.defaults(List(5) { key("zone $it", it + 30) }), pad)
        assertTrue(prefs.contains("pad_buttons_v2"))
        assertUntouched(before)
    }

    fun testVoiceDefaultsAreTheDocumentedKeys() {
        val voice = VoiceStore(prefs).load()
        fun chords(slots: List<Slot>) = slots.map { slot -> (slot.steps.single() as BindingStep.Key).let { KeyCatalog.chordLabel(it.key, it.mods) } }
        assertEquals(listOf("Super+Home", "Super+End"), chords(voice.primary))
        assertEquals(listOf("Ctrl+Super+Menu", "Ctrl+Menu", "Alt+Menu", "Super+Menu"), chords(voice.gruve))
        assertEquals(listOf("Previous Track", "Media Play", "Next Track", "Volume Down", "Volume Up"), chords(voice.media))
        assertTrue(voice.phrases.isNotEmpty())
        val changed = voice.copy(primary = listOf(macro), phrases = listOf(Phrase("a \"b\"", "c"), Phrase("d")))
        VoiceStore(prefs).save(changed)
        assertEquals(changed, VoiceStore(prefs).load())
    }

    fun testNewPhoneActionsAreStoredInADeck() {
        val store = DeckStore(prefs)
        val page = DeckPage.of("Phone", 5, 2, BindingStep.Local.entries.map { Slot(it.label, listOf(it)) })
        val deck = store.load().run { copy(pinned = pinned + null, pages = pages + page) }
        store.save(deck)
        assertEquals(deck, DeckStore(prefs).load())
    }

    fun testResizingKeepsPositionsAndRefusesToLoseKeys() {
        val page = DeckPage.of("x", 4, 2, listOf(key("a", 1), null, null, key("d", 4), key("e", 5)))
        fun labels(page: DeckPage?) = page!!.slots.joinToString("") { it?.label ?: "." }
        assertEquals("a..d.e....", labels(page.resized(5, 2)))
        assertEquals("ad.e..", labels(page.resized(3, 2)))
        assertEquals("ade", labels(page.resized(3, 1)))
        assertNull(DeckPage.of("x", 4, 1, List(4) { key("k", it + 1) }).resized(3, 1))
        try { DeckPage("x", 9, 1, List(9) { null }); fail("Accepted nine columns") } catch (_: IllegalArgumentException) {}
    }

    fun testPrefixKeyFollowsTheNewPrefix() {
        val deck = DeckStore(prefs).defaults()
        val changed = deck.withPrefix(key("C-a", 1, 1))
        assertEquals("C-a", changed.pages[1].slots[8]?.label)
        assertEquals(deck.pages[0], changed.pages[0])
        // A name the user gave it stays.
        val named = deck.copy(pages = listOf(DeckPage.of("x", 3, 1, listOf(Slot("Leader", listOf(BindingStep.Preset("tmux.prefix")))))))
        assertEquals("Leader", named.withPrefix(key("C-a", 1, 1)).pages[0].slots[0]?.label)
    }

    fun testUiStateSurvivesUnknownValues() {
        val state = UiState(prefs)
        assertEquals(listOf(FaceId.KEYS, Detent.PEEK, 0, TapMode.HOLD, true, StripSide.RIGHT, 1f),
            listOf(state.face, state.detent, state.page, state.tapMode, state.naturalScroll, state.stripSide, state.speed))
        state.tapMode = TapMode.TAPDRAG
        assertEquals("tapdrag", prefs.getString("pointer_tap_mode", null))
        assertEquals(TapMode.TAPDRAG, UiState(prefs).tapMode)
        prefs.edit().putString("ui_face", "hologram").putInt("ui_page", -4).commit()
        assertEquals(FaceId.KEYS, state.face)
        assertEquals(0, state.page)
    }
}
