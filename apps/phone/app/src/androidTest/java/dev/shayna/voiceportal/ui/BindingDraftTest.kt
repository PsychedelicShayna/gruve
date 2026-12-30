package dev.shayna.voiceportal.ui

import android.content.SharedPreferences
import android.test.AndroidTestCase
import dev.shayna.voiceportal.BindingLibrary
import dev.shayna.voiceportal.BindingStep
import dev.shayna.voiceportal.DeckStore
import dev.shayna.voiceportal.KeyCatalog
import dev.shayna.voiceportal.KeyMode
import dev.shayna.voiceportal.PhoneAction
import dev.shayna.voiceportal.Slot

/** What the binding sheet does to a binding, without the views. */
class BindingDraftTest : AndroidTestCase() {
    private lateinit var prefs: SharedPreferences
    private lateinit var library: BindingLibrary
    private val esc = BindingStep.Key(63)
    private val tab = BindingStep.Key(61)
    private val prefix = BindingStep.Preset("tmux.prefix")

    override fun setUp() {
        super.setUp()
        prefs = context.getSharedPreferences("binding-draft-test", 0)
        prefs.edit().clear().commit()
        library = BindingLibrary(prefs) { Slot("C-b", listOf(BindingStep.Key(2, 1))) }
    }

    override fun tearDown() {
        prefs.edit().clear().commit()
        super.tearDown()
    }

    private fun draft(label: String, vararg steps: BindingStep) = BindingDraft(Slot(label, steps.toList()), library) { "C-b" }

    fun testLabelFollowsTheFirstStepUntilItHasANameOfItsOwn() {
        val key = draft("Esc", esc)
        assertTrue(key.simple)
        key.put(0, tab)
        assertEquals(Slot("Tab", listOf(tab)), key.result())
        key.insert(1, esc)
        assertEquals("Tab", key.label)
        key.move(1, 0)
        assertEquals("Esc", key.label)

        val named = draft("Leave", esc)
        assertTrue(named.ownLabel)
        assertFalse(named.simple)
        named.put(0, tab)
        assertEquals("Leave", named.result().label)
        assertEquals("Tab", named.suggestion)
        named.label = "  "
        assertTrue(named.simple)
        assertEquals("Tab", named.result().label)
        named.label = " Go "
        assertEquals("Go", named.result().label)
    }

    fun testANewBindingIsNamedAfterItsFirstStep() {
        fun named(step: BindingStep) = draft("").also { BindingCursor(it).put(step) }.result().label
        assertEquals("Ctrl+C", named(BindingStep.Key(3, 1)))
        assertEquals("KP 8", named(BindingStep.Key(134)))
        assertEquals("hello", named(BindingStep.Text(" hello\nthere")))
        assertEquals("a sentence th…", named(BindingStep.Text("a sentence that is long")))
        assertEquals("lights-off", named(BindingStep.Action("lights-off")))
        assertEquals("C-b", named(prefix))
        assertEquals("Ctrl+Alt", named(BindingStep.Modifier(3)))
        assertEquals("Right click", named(BindingStep.Pointer(3)))
        for (action in PhoneAction.entries) assertTrue(named(action.step).isNotEmpty())
    }

    fun testAPrefixKeyIsNamedAfterThePrefix() {
        var name = "C-b"
        fun draft(label: String, step: BindingStep) = BindingDraft(Slot(label, listOf(step)), library) { name }
        val key = draft("Esc", esc)
        key.put(0, prefix)
        assertEquals("C-b", key.label)
        val old = draft("C-b", prefix); val own = draft("Prefix", prefix)
        assertTrue(old.simple)
        // The prefix gets another key while the sheets are open.
        name = "Ctrl+A"
        assertEquals(listOf("Ctrl+A", "Ctrl+A", "Prefix"), listOf(key, old, own).map { it.result().label })
    }

    /** Labels that the app gave its own keys say what the key is, so they have to change with it. */
    fun testLabelsOfTheDefaultsCountAsNames() {
        val pages = DeckStore(prefs).pages()
        for (slot in pages.first { it.name == "Navigate" }.slots + pages.first { it.name == "Symbols" }.slots) {
            val key = slot!!.steps.single() as BindingStep.Key
            // The minus sign that is easier to see is not the character of the key.
            if (key.key != 67) assertTrue(slot.label, BindingDraft(slot, library).simple)
        }
        for (slot in DeckStore(prefs).defaults().pinned) assertTrue(BindingDraft(slot!!, library).simple)
        assertTrue(draft("C-L", BindingStep.Key(12, 1)).simple)
        assertTrue(draft("S-Tab", BindingStep.Key(61, 4)).simple)
        assertFalse(draft("Paste", BindingStep.Key(22, 1)).simple)
        for (key in KeyCatalog.keys) assertTrue(key.label, BindingDraft(Slot(key.label, listOf(BindingStep.Key(key.id))), library).simple)
    }

    fun testProblemsAreInPlainWords() {
        assertEquals("Add a step first, or give the button a label.", draft("").problem())
        assertNull(draft("Later").problem())
        assertEquals("There is no text yet.", draft("", BindingStep.Text("")).problem())
        assertEquals("This text is too long or has characters that cannot be sent.", draft("", BindingStep.Text("a\u0000")).problem())
        assertEquals("Step 2: Only letters, digits, - and _.", draft("", esc, BindingStep.Action("two words")).problem())
        assertEquals("At most 64 characters.", draft("", BindingStep.Action("a".repeat(65))).problem())
        assertEquals("Choose at least one modifier.", draft("", BindingStep.Modifier(0)).problem())
        assertEquals("This preset does not exist any more.", draft("", BindingStep.Preset("gone")).problem())
        assertNull(draft("", prefix, BindingStep.Key(3), BindingStep.Pointer(1, KeyMode.PRESS), BindingStep.Keyboard).problem())
        // A step of a newer version is kept. It may work again after an update.
        val unknown = BindingStep.Unknown("""{"type":"dance"}""")
        assertEquals(listOf(unknown, esc), draft("New", unknown, esc).also { assertNull(it.problem()) }.result().steps)
    }

    fun testChangesAreNoticed() {
        val draft = draft("Two", esc, tab)
        assertFalse(draft.changed)
        draft.move(0, 1)
        assertEquals(listOf(tab, esc), draft.steps)
        assertTrue(draft.changed)
        assertEquals(tab, draft.remove(0))
        draft.insert(1, tab)
        assertFalse(draft.changed)
        draft.reset(Slot("Esc", listOf(esc)))
        assertTrue(draft.changed && draft.simple)
    }

    fun testAnEmptiedStepKeepsItsPlace() {
        val draft = draft("Macro", esc, BindingStep.Text("a"), tab)
        val cursor = BindingCursor(draft, 1)
        cursor.clear()
        assertEquals(listOf(esc, tab), draft.steps)
        assertNull(cursor.step)
        cursor.put(BindingStep.Text("b"))
        assertEquals(listOf(esc, BindingStep.Text("b"), tab), draft.steps)

        val added = BindingCursor(draft)
        added.clear()
        added.put(prefix); added.put(prefix)
        assertEquals(4, draft.steps.size)
        BindingCursor(draft, 3).unfold(library.find("tmux.nextPane")!!.steps)
        assertEquals(listOf(prefix, BindingStep.Key(15)), draft.steps.drop(3))
    }

    fun testDraggedStepsMakeWay() {
        assertEquals(listOf(2, 2, 3, 1, 0, 4), listOf(0f, 29f, 31f, -31f, -900f, 900f).map { BindingOrder.target(2, it, 60f, 5) })
        assertEquals(listOf(0, 0, -1, -1, 0), (0..4).map { BindingOrder.shift(it, 1, 3) })
        assertEquals(listOf(1, 1, 0, 0), (0..3).map { BindingOrder.shift(it, 2, 0) })
        assertEquals(listOf(0, 0, 0), (0..2).map { BindingOrder.shift(it, 1, 1) })
    }
}
