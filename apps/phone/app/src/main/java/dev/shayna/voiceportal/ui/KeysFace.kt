package dev.shayna.voiceportal.ui

import android.view.View
import dev.shayna.voiceportal.FaceId

/**
 * The keys of the deck: the pinned row at the bottom, where the modifiers are, and above it the pages
 * of [EditSession.deck]. The page is [dev.shayna.voiceportal.UiState.page], which may point behind the
 * last one.
 *
 * What a key does under a finger is in [SlotKey], and moving keys about is in [KeysBoard]. Settings of
 * a page are behind the title of the grabber in edit mode, see [KeysPages].
 */
class KeysFace(private val host: Host) : Face {
    private val pinned = KeysBoard(host, ::movePinned)
    private val keys = KeysBoard(host, ::moveKey)

    override val id = FaceId.KEYS
    override val primary: View get() = pinned
    override val more: View get() = keys
    override val moreHeight = 400f
    override val pageCount get() = host.edit.deck.pages.size
    override val page get() = host.ui.page.coerceIn(0, pageCount - 1)
    override val title get() = host.edit.deck.pages[page].name + if (host.editing) " · settings" else ""

    override fun turnPage(step: Int) {
        host.ui.page = (page + step).mod(pageCount)
        // Bind and Delete must not work on a key that is no longer in sight.
        if (host.edit.selection is Selection.Key) host.edit.selection = null
        refresh()
    }

    override fun refresh() {
        val deck = host.edit.deck
        pinned.show(deck.pinned.size, deck.pinned) { Selection.Pinned(it) }
        val page = page
        keys.show(deck.pages[page].columns, deck.pages[page].slots) { Selection.Key(page, it) }
    }

    override fun onRemoteChanged() { pinned.update(); keys.update() }

    override fun onTitleTap(): Boolean {
        if (!host.editing) return false
        KeysPages(host).open()
        return true
    }

    private fun movePinned(from: Int, to: Int) {
        val deck = host.edit.deck
        host.edit.changeDeck(deck.copy(pinned = deck.pinned.swapped(from, to)))
        host.edit.selection = Selection.Pinned(to)
    }

    private fun moveKey(from: Int, to: Int) {
        val deck = host.edit.deck
        val page = page
        host.edit.changeDeck(deck.copy(pages = deck.pages.mapIndexed { i, old -> if (i == page) old.copy(slots = old.slots.swapped(from, to)) else old }))
        host.edit.selection = Selection.Key(page, to)
    }
}
