// STUB: replaced by lane deck
package dev.shayna.voiceportal.ui

import dev.shayna.voiceportal.FaceId
import dev.shayna.voiceportal.Slot

/** The pinned row and the pages of [EditSession.deck]. The page is [dev.shayna.voiceportal.UiState.page], and may point behind the last one. */
class KeysFace(private val host: Host) : Face {
    override val id = FaceId.KEYS
    override val primary = KeyGrid(host.context, 4)
    override val more = KeyGrid(host.context, 4)
    override val moreHeight = 400f
    override val pageCount get() = host.edit.deck.pages.size
    override val page get() = host.ui.page.coerceIn(0, pageCount - 1)
    override val title get() = host.edit.deck.pages[page].name

    override fun turnPage(step: Int) {
        host.ui.page = (page + step).mod(pageCount)
        refresh()
    }

    override fun refresh() {
        val deck = host.edit.deck
        fill(primary, deck.pinned.size, deck.pinned) { Selection.Pinned(it) }
        val page = page
        fill(more, deck.pages[page].columns, deck.pages[page].slots) { Selection.Key(page, it) }
    }

    private fun fill(grid: KeyGrid, columns: Int, slots: List<Slot?>, place: (Int) -> Selection) {
        grid.columns = columns
        while (grid.childCount > slots.size) grid.removeViewAt(grid.childCount - 1)
        while (grid.childCount < slots.size) grid.addView(SlotKey(host))
        slots.forEachIndexed { i, slot -> (grid.getChildAt(i) as SlotKey).show(slot, place(i)) }
    }

    override fun onRemoteChanged() {
        for (grid in listOf(primary, more)) for (i in 0 until grid.childCount) (grid.getChildAt(i) as SlotKey).update()
    }
}
