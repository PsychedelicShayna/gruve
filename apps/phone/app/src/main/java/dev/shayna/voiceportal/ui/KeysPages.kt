package dev.shayna.voiceportal.ui

import android.text.InputFilter
import android.view.View
import android.view.ViewGroup
import android.widget.LinearLayout
import dev.shayna.voiceportal.Deck
import dev.shayna.voiceportal.DeckPage
import dev.shayna.voiceportal.DeckStore
import dev.shayna.voiceportal.Detent

/**
 * The settings of the page of the Keys face that is in front: its name, its size and its place among
 * the others. Also adds and deletes pages, and opens the tmux prefix, which belongs to all of them.
 *
 * Every tap changes the layout at once and is one step to undo, like a drag. Only the name waits until
 * the sheet closes, or each letter would be a step.
 */
internal class KeysPages(private val host: Host) {
    private val context = host.context
    private var index = host.ui.page.coerceIn(0, deck.pages.lastIndex)
    private var deleted = false

    private val deck: Deck get() = host.edit.deck
    private val page: DeckPage get() = deck.pages[index]

    private val name = Field(context, "Name").apply { input.filters = arrayOf(InputFilter.LengthFilter(24)) }
    private val columns = DeckPage.COLUMNS.associateWith { size -> Chip(context, "$size") { resize(size, page.rows) } }
    private val rows = DeckPage.ROWS.associateWith { size -> Chip(context, "$size") { resize(page.columns, size) } }
    private val room = words(context, size = Theme.TEXT_SMALL, color = Theme.DIM)
    private val earlier = key("‹ Earlier") { move(-1) }
    private val later = key("Later ›") { move(1) }
    private val add = key("Add a page") { host.openSheet(templates()) }
    private val delete = key("Delete this page", look = Look.DANGER) { remove() }
    private val prefix = key("tmux prefix", Shape.TILE) { host.editBinding(Selection.Setting.TMUX_PREFIX) }

    private val sheet: Sheet = Sheet("", LinearLayout(context).apply {
        orientation = LinearLayout.VERTICAL
        clipChildren = false
        val wide = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT)
        addView(name, wide)
        addView(SectionLabel(context, "Columns")); addView(chips(columns), wide)
        addView(SectionLabel(context, "Rows")); addView(chips(rows), wide)
        addView(room, wide)
        addView(SectionLabel(context, "Order")); addView(pair(earlier, later), wide)
        addView(SectionLabel(context, "Pages")); addView(pair(add, delete), wide)
        addView(SectionLabel(context, "All pages")); addView(prefix, wide)
    }, footer = key("Done", look = Look.PRIMARY) { close() }, onClosed = ::closed)

    private val changed = ::draw

    fun open() {
        // The selected key may be somewhere else after this, and another one in its place.
        host.edit.selection = null
        name.text = page.name
        host.edit.addListener(changed)
        draw()
        host.openSheet(sheet)
    }

    private fun close() { sheet.close() }

    private fun closed() {
        host.edit.removeListener(changed)
        if (!deleted && index <= deck.pages.lastIndex) rename()
    }

    private fun draw() {
        if (deleted || index > deck.pages.lastIndex) return
        val page = page
        val used = page.slots.count { it != null }
        sheet.title = "Page ${index + 1} of ${deck.pages.size}"
        for ((size, chip) in columns) { chip.on = size == page.columns; chip.isEnabled = size * page.rows >= used }
        for ((size, chip) in rows) { chip.on = size == page.rows; chip.isEnabled = page.columns * size >= used }
        room.text = if ((columns + rows).values.all { it.isEnabled }) "" else "This page has $used keys. Sizes with fewer places are switched off, so that none is lost."
        room.visibility = if (room.text.isEmpty()) View.GONE else View.VISIBLE
        earlier.isEnabled = index > 0
        later.isEnabled = index < deck.pages.lastIndex
        delete.isEnabled = deck.pages.size > 1
        prefix.sub = deck.prefix.label
    }

    // ------------------------------------------------------------- changes

    private fun change(pages: List<DeckPage>, front: Int = index) {
        // The Keys face reads its page as soon as the layout changes.
        host.ui.page = front; index = front
        host.edit.changeDeck(deck.copy(pages = pages))
    }

    private fun rename() {
        val wanted = name.text.trim()
        if (wanted.isEmpty() || wanted == page.name) return
        change(deck.pages.mapIndexed { i, old -> if (i == index) old.copy(name = wanted) else old })
    }

    private fun resize(columns: Int, rows: Int) {
        val next = page.resized(columns, rows) ?: return
        change(deck.pages.mapIndexed { i, old -> if (i == index) next else old })
    }

    private fun move(by: Int) {
        val to = index + by
        if (to in deck.pages.indices) change(deck.pages.swapped(index, to), to)
    }

    private fun remove() {
        if (deck.pages.size < 2) return
        val gone = page.name
        deleted = true
        change(deck.pages.filterIndexed { i, _ -> i != index }, minOf(index, deck.pages.lastIndex - 1))
        sheet.close()
        host.toast("“$gone” is deleted. Undo brings it back.")
    }

    private fun insert(new: DeckPage) {
        rename()
        change(deck.pages.toMutableList().apply { add(index + 1, new) }, index + 1)
        // From here on the sheet would show the new page under the name of the old one.
        name.text = new.name
        host.closeSheets()
        host.setDetent(Detent.OPEN)
    }

    /** What a new page can start with. */
    private fun templates(): Sheet {
        val list = KeyGrid(context, 2, Theme.TILE_HEIGHT)
        fun offer(page: DeckPage, about: String) = list.addView(key(page.name, Shape.TILE) { insert(page.copy(name = free(page.name))) }.apply { sub = about })
        offer(DeckPage.of("New page", 4, 3), "4 × 3, no keys yet")
        for (page in DeckStore(host.prefs).pages()) offer(page, page.slots.filterNotNull().joinToString(" ") { it.label })
        return Sheet("Add a page", list)
    }

    /** The name, or the name with a number if there is such a page. */
    private fun free(name: String): String {
        val taken = deck.pages.map { it.name }
        return if (name !in taken) name else generateSequence(2) { it + 1 }.map { "$name $it" }.first { it !in taken }
    }

    // --------------------------------------------------------------- parts

    /** Everything here acts on the lift, because the sheet scrolls. */
    private fun key(label: String, shape: Shape = Shape.KEY, look: Look = Look.NORMAL, act: () -> Unit) =
        KeyButton(context, shape).apply { this.label = label; this.look = look; fireOnLift = true; onPress = act }

    private fun chips(all: Map<Int, Chip>) = FlowRow(context).apply { all.values.forEach(::addView) }
    private fun pair(left: View, right: View) = KeyGrid(context, 2).apply { addView(left); addView(right) }
}
