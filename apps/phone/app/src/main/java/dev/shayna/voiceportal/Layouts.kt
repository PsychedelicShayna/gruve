package dev.shayna.voiceportal

import android.content.SharedPreferences
import org.json.JSONArray
import org.json.JSONObject

/**
 * One saved part of the layout under its own key. The first [load] creates it from what older versions
 * left behind. After that only the new key is read and written.
 *
 * A value that cannot be read shows [defaults] and stays stored until the next [save], so that a bug
 * or a newer version cannot cost the user their layout.
 *
 * The layouts are immutable. Keep the old one for undo and hand the changed one to [save].
 */
abstract class LayoutStore<T : Any> internal constructor(private val prefs: SharedPreferences, private val key: String) {
    private var raw: String? = null
    private var value: T? = null

    /** Cheap to call for every press: what is stored is read again only when it has changed. */
    fun load(): T {
        val stored = prefs.getString(key, null) ?: return migrate(LegacyLayout(prefs)).also(::save)
        value?.takeIf { stored == raw }?.let { return it }
        return (try { decode(stored) } catch (_: Exception) { defaults() }).also { raw = stored; value = it }
    }

    fun save(layout: T) {
        val text = encode(layout)
        prefs.edit().putString(key, text).apply()
        raw = text; value = layout
    }

    /** What a fresh install starts with, for "Reset to default". */
    abstract fun defaults(): T
    internal abstract fun migrate(old: LegacyLayout): T
    internal abstract fun encode(layout: T): String
    internal abstract fun decode(stored: String): T
}

/** The floating buttons on the trackpad. */
class PadStore(private val prefs: SharedPreferences) : LayoutStore<List<PadButton>>(prefs, "pad_buttons_v2") {
    override fun defaults() = PadButtonLayout.defaults(LegacyLayout.ZONES)
    internal override fun migrate(old: LegacyLayout) = PadButtonLayout.load(prefs, PadButtonLayout.defaults(old.zones))
    internal override fun encode(layout: List<PadButton>) = PadButtonLayout.encode(layout)
    internal override fun decode(stored: String) = PadButtonLayout.decode(stored)
}

/** A grid of keys. [slots] runs row by row from the top and has exactly [columns] × [rows] places. */
data class DeckPage(val name: String, val columns: Int, val rows: Int, val slots: List<Slot?>) {
    init {
        require(columns in COLUMNS && rows in ROWS && slots.size == columns * rows) { "Not a grid of keys" }
    }

    fun with(index: Int, slot: Slot?) = copy(slots = slots.toMutableList().also { it[index] = slot })

    /**
     * The page with another size. A key keeps its row and column if that still exists. The others move
     * to free places in order. Null if there are more keys than places, because none may be lost.
     */
    fun resized(columns: Int, rows: Int): DeckPage? {
        if (slots.count { it != null } > columns * rows) return null
        val next = arrayOfNulls<Slot>(columns * rows)
        val homeless = ArrayList<Slot>()
        slots.forEachIndexed { index, slot ->
            val row = index / this.columns; val column = index % this.columns
            if (slot == null) return@forEachIndexed
            if (row < rows && column < columns) next[row * columns + column] = slot else homeless += slot
        }
        for (slot in homeless) next[next.indexOf(null)] = slot
        return DeckPage(name, columns, rows, next.toList())
    }

    companion object {
        val COLUMNS = 3..8
        val ROWS = 1..4

        /** Fills up with empty places. [slots] have to fit. */
        fun of(name: String, columns: Int, rows: Int, slots: List<Slot?> = emptyList()) =
            DeckPage(name, columns, rows, slots + List(columns * rows - slots.size) { null })
    }
}

/**
 * The Keys face: the [pinned] row at the bottom and the pages above it.
 *
 * [prefix] is the tmux prefix that the built-in presets send. [previousPane] and [nextPane] are what a
 * four-finger swipe on the trackpad runs. All three were settings of the old dock.
 */
data class Deck(
    val pinned: List<Slot?>,
    val pages: List<DeckPage>,
    val prefix: Slot,
    val previousPane: Slot,
    val nextPane: Slot,
) {
    init { require(pinned.isNotEmpty() && pages.isNotEmpty()) { "The deck needs a row and a page" } }

    /** Position of the page for [PhoneAction.OPEN_AUX], or -1. */
    val auxPage: Int get() = pages.indexOfFirst { it.name == AUX }

    /** Changes the prefix everywhere, including the label of keys that send only the prefix. */
    fun withPrefix(slot: Slot): Deck {
        fun relabel(key: Slot?) = if (key?.steps == PREFIX_KEY && key.label == prefix.label) key.copy(label = slot.label) else key
        return copy(prefix = slot, pinned = pinned.map(::relabel), pages = pages.map { it.copy(slots = it.slots.map(::relabel)) })
    }

    companion object {
        const val AUX = "Aux"
        internal val PREFIX_KEY = listOf(BindingStep.Preset("tmux.prefix"))
    }
}

class DeckStore(prefs: SharedPreferences) : LayoutStore<Deck>(prefs, "deck_v1") {
    override fun defaults() = Deck(LegacyLayout.MODIFIERS, pages(), LegacyLayout.PREFIX[0], LegacyLayout.PANES[0], LegacyLayout.PANES[1])

    /** The pages of a fresh install, also useful as a start for a new page. */
    fun pages(): List<DeckPage> {
        fun key(label: String, id: Int, mods: Int = 0) = Slot(label, listOf(BindingStep.Key(id, mods)))
        fun tmux(label: String, id: Int) = Slot(label, Deck.PREFIX_KEY + BindingStep.Key(id))
        return listOf(
            DeckPage("Navigate", 4, 3, listOf(
                key("Esc", 63), key("Tab", 61), key("⌫", 59), key("⏎", 62),
                key("Home", 49), key("PgUp", 55), key("PgDn", 56), key("End", 50),
                key("←", 51), key("↓", 54), key("↑", 53), key("→", 52))),
            DeckPage("tmux", 4, 3, listOf(
                tmux("New win", 3), tmux("Split ─", 79), tmux("Split │", 93), tmux("Zoom", 26),
                tmux("‹ Win", 16), tmux("Win ›", 14), tmux("Copy mode", 71), tmux("Detach", 4),
                Slot("C-b", Deck.PREFIX_KEY), Slot("‹ Pane", listOf(BindingStep.Preset("tmux.previousPane"))),
                Slot("Pane ›", listOf(BindingStep.Preset("tmux.nextPane"))), tmux("Last", 12))),
            DeckPage("Edit", 4, 3, listOf(
                key("Undo", 26, 1), key("Redo", 26, 5), key("Find", 6, 1), key("Save", 19, 1),
                key("Select all", 1, 1), key("Cut", 24, 1), key("Del", 58), key("S-Tab", 61, 4),
                key("Copy", 3, 1), key("Paste", 22, 1), key("C-L", 12, 1), key("C-R", 18, 1))),
            DeckPage("Symbols", 6, 3, listOf(
                key("~", 81), key("`", 80), key("\\", 77), key("^", 94), key("&", 95), key("*", 96),
                key("[", 71), key("]", 72), key("{", 73), key("}", 74), key("<", 86), key(">", 87),
                key("/", 69), key("|", 70), key("−", 67), key("_", 82), key("=", 83), key("+", 84))),
        )
    }

    /**
     * Whoever had an older version gets exactly the keys they had, whether they had changed them or
     * not: the dock, Aux and the panel each become pages. Without an older version there is nothing to
     * keep, and the pages of a fresh install apply.
     */
    internal override fun migrate(old: LegacyLayout): Deck {
        if (!old.exists) return defaults()
        // The arrows are the bottom row, next to the thumb. The Aux toggle is gone, since a page
        // replaces it, but a key that the user had put in its place is kept.
        val dock = DeckPage("Arrows", 4, 2,
            listOf(Slot(old.prefix.label, Deck.PREFIX_KEY), old.panes[0], old.panes[1], old.auxToggle) + old.arrows)
        return Deck(old.modifiers, listOf(dock, DeckPage(Deck.AUX, 4, 4, old.aux.map(::filled))) + panel(old.panel),
            old.prefix, old.panes[0], old.panes[1])
    }

    /** The old panel scrolled sideways and had pages of its own, so it can need more than one here. */
    private fun panel(old: LegacyLayout.Panel): List<DeckPage> {
        val columns = old.columns.coerceIn(DeckPage.COLUMNS); val rows = old.rows.coerceIn(DeckPage.ROWS)
        return old.slots.map(::filled).chunked(columns * rows).mapIndexed { i, slots ->
            DeckPage.of(if (i == 0) "Panel" else "Panel ${i + 1}", columns, rows, slots)
        }
    }

    /** Older versions stored an empty place as a key without a name that does nothing. */
    private fun filled(slot: Slot): Slot? = slot.takeUnless { it.steps.isEmpty() && it.label.isBlank() }

    internal override fun encode(layout: Deck): String = JSONObject()
        .put("pinned", encodeSlots(layout.pinned))
        .put("pages", JSONArray().apply {
            layout.pages.forEach { page ->
                put(JSONObject().put("name", page.name).put("columns", page.columns).put("rows", page.rows)
                    .put("slots", encodeSlots(page.slots)))
            }
        })
        .put("prefix", SlotCodec.encode(layout.prefix))
        .put("previous_pane", SlotCodec.encode(layout.previousPane))
        .put("next_pane", SlotCodec.encode(layout.nextPane))
        .toString()

    internal override fun decode(stored: String): Deck {
        val root = JSONObject(stored)
        val pages = root.getJSONArray("pages")
        return Deck(
            decodeSlots(root.getJSONArray("pinned")),
            List(pages.length()) { index ->
                val page = pages.getJSONObject(index)
                DeckPage(page.getString("name"), page.getInt("columns"), page.getInt("rows"), decodeSlots(page.getJSONArray("slots")))
            },
            SlotCodec.decode(root.getJSONObject("prefix")),
            SlotCodec.decode(root.getJSONObject("previous_pane")),
            SlotCodec.decode(root.getJSONObject("next_pane")),
        )
    }
}

/** Something to say to GRUVE, and what it does. The phone only shows it. The microphone carries it. */
data class Phrase(val text: String, val meaning: String = "")

/** The Voice face. [primary] is the bottom row. Actions the computer offers are in [MicSnapshot.hostActions]. */
data class VoiceLayout(val primary: List<Slot>, val gruve: List<Slot>, val media: List<Slot>, val phrases: List<Phrase>)

class VoiceStore(prefs: SharedPreferences) : LayoutStore<VoiceLayout>(prefs, "voice_v1") {
    /**
     * The key bindings and phrases that GRUVE documents for the desktop. The phrases need a listener
     * that is set up for them, which the phone cannot see.
     */
    override fun defaults(): VoiceLayout {
        fun key(label: String, id: Int, mods: Int = 0) = Slot(label, listOf(BindingStep.Key(id, mods)))
        return VoiceLayout(
            primary = listOf(key("Dictate", 49, 8), key("Hush", 50, 8)),
            gruve = listOf(key("Menu", 64, 9), key("Read aloud", 64, 1), key("Recognition", 64, 2), key("Voice", 64, 8)),
            media = listOf(key("Prev", 161), key("Play", 158), key("Next", 162), key("Vol −", 156), key("Vol +", 157)),
            phrases = listOf(
                Phrase("Hey Groove, …", "Asks Number One"),
                Phrase("Hey Groove, steer, …", "Corrects what it is doing"),
                Phrase("Hey Groove, queue …", "Comes after what it is doing"),
                Phrase("Hey Groove, interrupt", "Stops it and listens to you"),
                Phrase("Command Home", "Starts dictation"),
                Phrase("over", "Ends dictation and pastes"),
                Phrase("submit over", "Ends dictation, pastes and presses Enter"),
            ),
        )
    }

    // The Voice face is new, so older versions have nothing to bring along.
    internal override fun migrate(old: LegacyLayout) = defaults()

    internal override fun encode(layout: VoiceLayout): String = JSONObject()
        .put("primary", encodeSlots(layout.primary)).put("gruve", encodeSlots(layout.gruve)).put("media", encodeSlots(layout.media))
        .put("phrases", JSONArray().apply { layout.phrases.forEach { put(JSONObject().put("text", it.text).put("meaning", it.meaning)) } })
        .toString()

    internal override fun decode(stored: String): VoiceLayout {
        val root = JSONObject(stored)
        fun slots(name: String) = decodeSlots(root.getJSONArray(name)).filterNotNull()
        val phrases = root.getJSONArray("phrases")
        return VoiceLayout(slots("primary"), slots("gruve"), slots("media"),
            List(phrases.length()) { phrases.getJSONObject(it).run { Phrase(getString("text"), optString("meaning", "")) } })
    }
}

private fun encodeSlots(slots: List<Slot?>) = JSONArray().apply { slots.forEach { put(it?.let(SlotCodec::encode) ?: JSONObject.NULL) } }
private fun decodeSlots(array: JSONArray): List<Slot?> =
    List(array.length()) { if (array.isNull(it)) null else SlotCodec.decode(array.getJSONObject(it)) }
