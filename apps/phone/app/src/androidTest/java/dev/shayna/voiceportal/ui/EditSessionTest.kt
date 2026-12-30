package dev.shayna.voiceportal.ui

import android.content.SharedPreferences
import android.test.AndroidTestCase
import dev.shayna.voiceportal.BindingStep
import dev.shayna.voiceportal.DeckStore
import dev.shayna.voiceportal.PadStore
import dev.shayna.voiceportal.Slot
import dev.shayna.voiceportal.VoiceStore

class EditSessionTest : AndroidTestCase() {
    private lateinit var prefs: SharedPreferences
    private lateinit var edit: EditSession
    private val enter = Slot("Enter", listOf(BindingStep.Key(62)))

    override fun setUp() {
        super.setUp()
        prefs = context.getSharedPreferences("edit-session-test", 0)
        prefs.edit().clear().commit()
        edit = session()
    }

    override fun tearDown() {
        prefs.edit().clear().commit()
        super.tearDown()
    }

    /** Reads only what is saved, like the next start of the app. */
    private fun session() = EditSession(PadStore(prefs), DeckStore(prefs), VoiceStore(prefs))

    fun testUndoCoversAllLayoutsAndSavesAtTheEnd() {
        val pad = edit.pad; val deck = edit.deck; val voice = edit.voice
        edit.begin()
        edit.rebind(Selection.Pad(pad[0].id), enter)
        edit.rebind(Selection.Key(0, 0), enter)
        edit.rebind(Selection.Voice(VoiceGroup.MEDIA, voice.media.size), enter)
        assertEquals(enter, edit.voice.media.last())
        assertEquals(pad, session().pad)

        edit.undo()
        assertEquals(voice, edit.voice)
        assertEquals(enter, edit.deck.pages[0].slots[0])
        edit.undo(); edit.undo()
        assertFalse(edit.canUndo)
        assertEquals(pad to deck, edit.pad to edit.deck)
        edit.redo(); edit.redo()
        edit.changeDeck(edit.deck.copy(previousPane = enter))
        assertFalse(edit.canRedo)

        edit.end()
        assertFalse(edit.active || edit.canUndo)
        val saved = session()
        assertEquals(enter, saved.pad[0].slot)
        assertEquals(enter, saved.deck.pages[0].slots[0])
        assertEquals(enter, saved.deck.previousPane)
        assertEquals(voice, saved.voice)
    }

    fun testSavingInTheMiddleKeepsTheSteps() {
        edit.begin()
        edit.rebind(Selection.Pinned(0), null)
        edit.save()
        assertNull(session().deck.pinned[0])
        edit.undo()
        edit.end()
        assertNotNull(session().deck.pinned[0])
    }

    fun testOutsideEditModeAChangeIsSavedAtOnce() {
        edit.rebind(Selection.Setting.NEXT_PANE, enter)
        assertEquals(enter, session().deck.nextPane)
        assertFalse(edit.canUndo)
        edit.selection = Selection.Pinned(0)
        assertNull(edit.selection)
    }

    fun testSelectionFollowsWhatExists() {
        edit.begin()
        var told = 0
        edit.addListener { told++ }
        val id = edit.newPadId()
        assertFalse(edit.pad.any { it.id == id })
        edit.changePad(edit.pad + edit.pad[0].copy(id = id, slot = enter))
        edit.selection = Selection.Pad(id)
        assertEquals(2, told)
        assertTrue(edit.canDelete && edit.canSendBack)
        edit.sendBack()
        assertEquals(id, edit.pad[0].id)
        assertFalse(edit.canSendBack)
        // The place goes away by undo, and by deleting.
        edit.undo(); edit.undo()
        assertNull(edit.selection)
        edit.redo()
        edit.selection = Selection.Pad(id)
        told = 0
        edit.delete()
        assertEquals(1, told)
        assertNull(edit.selection)

        edit.selection = Selection.Key(99, 0)
        assertNull(edit.selection)
        edit.selection = Selection.Voice(VoiceGroup.GRUVE, edit.voice.gruve.size)
        assertNotNull(edit.selection)
        assertFalse(edit.canDelete)
        edit.selection = Selection.Setting.TMUX_PREFIX
        assertFalse(edit.canDelete)

        // An emptied place of the deck still exists. A tile of the Voice face does not.
        edit.selection = Selection.Pinned(1)
        edit.delete()
        assertEquals(Selection.Pinned(1), edit.selection)
        assertFalse(edit.canDelete)
        edit.selection = Selection.Voice(VoiceGroup.PRIMARY, 0)
        edit.delete()
        assertNull(edit.selection)
        assertEquals(1, edit.voice.primary.size)
        edit.end()
        assertNull(edit.selection)
    }

    fun testDefaultsComeFromAFreshInstall() {
        val first = edit.pad[0]
        val key = edit.deck.pages[0].slots[0]
        edit.begin()
        edit.rebind(Selection.Pad(first.id), enter)
        edit.rebind(Selection.Key(0, 0), enter)
        assertEquals(first.slot, edit.default(Selection.Pad(first.id)))
        assertEquals(key, edit.default(Selection.Key(0, 0)))
        assertNull(edit.default(Selection.Pad(edit.newPadId())))
        // A page of the user's own has no default, even in the place of one that had.
        edit.changeDeck(edit.deck.copy(pages = listOf(edit.deck.pages[0].copy(name = "Mine"))))
        assertNull(edit.default(Selection.Key(0, 0)))
    }

    fun testANewPrefixRenamesTheKeysThatSendIt() {
        val old = edit.deck.prefix.label
        val before = edit.deck.pages.sumOf { page -> page.slots.count { it?.label == old } }
        assertTrue(before > 0)
        edit.rebind(Selection.Setting.TMUX_PREFIX, Slot("C-a", listOf(BindingStep.Key(1, 1))))
        assertEquals(before, edit.deck.pages.sumOf { page -> page.slots.count { it?.label == "C-a" } })
    }
}
