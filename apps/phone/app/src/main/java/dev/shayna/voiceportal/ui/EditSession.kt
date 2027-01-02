package dev.shayna.voiceportal.ui

import dev.shayna.voiceportal.Deck
import dev.shayna.voiceportal.DeckStore
import dev.shayna.voiceportal.PadButton
import dev.shayna.voiceportal.PadStore
import dev.shayna.voiceportal.Slot
import dev.shayna.voiceportal.VoiceLayout
import dev.shayna.voiceportal.VoiceStore

/** A place that can hold a binding. It names the place and not the binding, so it survives rebinding. */
sealed interface Selection {
    /** A floating button on the trackpad, by [PadButton.id]. */
    data class Pad(val id: Long) : Selection
    /** A place in the bottom row of the Keys face. It can be empty. */
    data class Pinned(val index: Int) : Selection
    /** A place on a page of the Keys face. It can be empty. */
    data class Key(val page: Int, val index: Int) : Selection
    /** A tile of the Voice face. An index one behind the last stands for a new tile. */
    data class Voice(val group: VoiceGroup, val index: Int) : Selection
    /** Bindings that are not a button anywhere: what the presets call the tmux prefix, and the four-finger swipes. */
    enum class Setting : Selection { TMUX_PREFIX, PREVIOUS_PANE, NEXT_PANE }
}

enum class VoiceGroup { PRIMARY, GRUVE, MEDIA }

/**
 * The layouts of pad, deck and Voice face as they are now, and every change to them.
 *
 * In edit mode the changes collect here, with one undo stack for all three, and [end] saves them.
 * Outside it a change is saved at once and cannot be undone.
 *
 * Views read [pad], [deck] and [voice] when they draw, never the stores. A drag shows its movement by
 * itself and calls [changePad] or [changeDeck] once, when the finger lifts: one gesture, one undo step.
 */
class EditSession(private val padStore: PadStore, private val deckStore: DeckStore, private val voiceStore: VoiceStore) {
    private data class Layouts(val pad: List<PadButton>, val deck: Deck, val voice: VoiceLayout)

    private var working: Layouts? = null
    private val undone = ArrayDeque<Layouts>()
    private val done = ArrayDeque<Layouts>()
    private val listeners = LinkedHashSet<() -> Unit>()

    val active: Boolean get() = working != null
    /** From the back to the front. */
    val pad: List<PadButton> get() = working?.pad ?: padStore.load()
    val deck: Deck get() = working?.deck ?: deckStore.load()
    val voice: VoiceLayout get() = working?.voice ?: voiceStore.load()

    /** Called after every change of a layout, of [selection] or of [active]. */
    fun addListener(listener: () -> Unit) { listeners += listener }
    fun removeListener(listener: () -> Unit) { listeners -= listener }
    private fun changed() = listeners.toList().forEach { it() }

    // ------------------------------------------------------------ selection

    /** Null outside edit mode, and whenever the selected place stops existing. */
    var selection: Selection? = null
        set(value) {
            val next = value?.takeIf { active && exists(it) }
            if (next != field) { field = next; changed() }
        }

    private fun exists(place: Selection): Boolean = when (place) {
        is Selection.Pad -> pad.any { it.id == place.id }
        is Selection.Pinned -> place.index in deck.pinned.indices
        is Selection.Key -> deck.pages.getOrNull(place.page)?.let { place.index in it.slots.indices } == true
        is Selection.Voice -> place.index in 0..tiles(place.group).size
        is Selection.Setting -> true
    }

    private fun tiles(group: VoiceGroup) = when (group) {
        VoiceGroup.PRIMARY -> voice.primary
        VoiceGroup.GRUVE -> voice.gruve
        VoiceGroup.MEDIA -> voice.media
    }

    /** The binding at a place. Null if the place is empty or does not exist. */
    fun slot(place: Selection): Slot? = when (place) {
        is Selection.Pad -> pad.firstOrNull { it.id == place.id }?.slot
        is Selection.Pinned -> deck.pinned.getOrNull(place.index)
        is Selection.Key -> deck.pages.getOrNull(place.page)?.slots?.getOrNull(place.index)
        is Selection.Voice -> tiles(place.group).getOrNull(place.index)
        Selection.Setting.TMUX_PREFIX -> deck.prefix
        Selection.Setting.PREVIOUS_PANE -> deck.previousPane
        Selection.Setting.NEXT_PANE -> deck.nextPane
    }

    /** What a fresh install has at this place, for "Reset to default". Null if there is no such thing. */
    fun default(place: Selection): Slot? = when (place) {
        is Selection.Pad -> padStore.defaults().firstOrNull { it.id == place.id }?.slot
        is Selection.Pinned -> deckStore.defaults().pinned.getOrNull(place.index)
        is Selection.Key -> deck.pages.getOrNull(place.page)?.let { page ->
            deckStore.pages().firstOrNull { it.name == page.name && it.columns == page.columns }?.slots?.getOrNull(place.index)
        }
        is Selection.Voice -> voiceStore.defaults().run {
            when (place.group) { VoiceGroup.PRIMARY -> primary; VoiceGroup.GRUVE -> gruve; VoiceGroup.MEDIA -> media }
        }.getOrNull(place.index)
        Selection.Setting.TMUX_PREFIX -> deckStore.defaults().prefix
        Selection.Setting.PREVIOUS_PANE -> deckStore.defaults().previousPane
        Selection.Setting.NEXT_PANE -> deckStore.defaults().nextPane
    }

    // -------------------------------------------------------------- changes

    fun changePad(next: List<PadButton>) = change(current().copy(pad = next))
    fun changeDeck(next: Deck) = change(current().copy(deck = next))
    fun changeVoice(next: VoiceLayout) = change(current().copy(voice = next))

    /** An id for a new pad button. It is never one of the first buttons, whose defaults would come back with it. */
    fun newPadId(): Long = (pad + padStore.defaults()).maxOf { it.id } + 1

    /**
     * Puts [slot] at a place. Null empties a place of the deck and removes a tile of the Voice face. A
     * pad button stays and loses its binding. The two swipes and the prefix cannot be emptied.
     */
    fun rebind(place: Selection, slot: Slot?) {
        if (!exists(place)) return
        fun List<Slot>.put(index: Int): List<Slot> = when {
            slot == null -> filterIndexed { i, _ -> i != index }
            index == size -> this + slot
            else -> mapIndexed { i, old -> if (i == index) slot else old }
        }
        when (place) {
            is Selection.Pad -> changePad(pad.map { if (it.id == place.id) it.copy(slot = slot ?: Slot("")) else it })
            is Selection.Pinned -> changeDeck(deck.copy(pinned = deck.pinned.mapIndexed { i, old -> if (i == place.index) slot else old }))
            is Selection.Key -> changeDeck(deck.copy(pages = deck.pages.mapIndexed { i, page -> if (i == place.page) page.with(place.index, slot) else page }))
            is Selection.Voice -> changeVoice(when (place.group) {
                VoiceGroup.PRIMARY -> voice.copy(primary = voice.primary.put(place.index))
                VoiceGroup.GRUVE -> voice.copy(gruve = voice.gruve.put(place.index))
                VoiceGroup.MEDIA -> voice.copy(media = voice.media.put(place.index))
            })
            is Selection.Setting -> if (slot != null) changeDeck(when (place) {
                Selection.Setting.TMUX_PREFIX -> deck.withPrefix(slot)
                Selection.Setting.PREVIOUS_PANE -> deck.copy(previousPane = slot)
                Selection.Setting.NEXT_PANE -> deck.copy(nextPane = slot)
            })
        }
    }

    val canDelete: Boolean get() = selection.let { it is Selection.Pad || (it !is Selection.Setting && it != null && slot(it) != null) }

    /** Removes the selected pad button, or empties the selected place. */
    fun delete() {
        val place = selection ?: return
        if (!canDelete) return
        if (place is Selection.Pad) changePad(pad.filter { it.id != place.id }) else rebind(place, null)
        if (place is Selection.Voice) selection = null
    }

    val canSendBack: Boolean get() = (selection as? Selection.Pad)?.let { pad.first().id != it.id } == true

    /** Puts the selected pad button behind all others. */
    fun sendBack() {
        val id = (selection as? Selection.Pad)?.id ?: return
        val (button, others) = pad.partition { it.id == id }
        changePad(button + others)
    }

    private fun current() = working ?: Layouts(padStore.load(), deckStore.load(), voiceStore.load())

    private fun change(next: Layouts) {
        val before = working
        if (next == current()) return
        if (before == null) store(next) else {
            done.addLast(before)
            if (done.size > STEPS) done.removeFirst()
            undone.clear()
            working = next
        }
        settle()
    }

    /** Drops a selection whose place is gone, and tells everyone once. */
    private fun settle() {
        val place = selection
        if (place != null && !exists(place)) selection = null else changed()
    }

    // ----------------------------------------------------------------- undo

    val canUndo: Boolean get() = done.isNotEmpty()
    val canRedo: Boolean get() = undone.isNotEmpty()

    fun undo() = step(done, undone)
    fun redo() = step(undone, done)

    private fun step(from: ArrayDeque<Layouts>, to: ArrayDeque<Layouts>) {
        val next = from.removeLastOrNull() ?: return
        to.addLast(current())
        working = next
        settle()
    }

    // ---------------------------------------------------------- begin, save

    /** Only the activity starts and ends it. Views call [Host.startEditing] and [Host.stopEditing]. */
    internal fun begin() {
        if (active) return
        working = current()
        changed()
    }

    /** Saves without leaving. Android may end the app at any time once it is in the background. */
    internal fun save() { working?.let(::store) }

    internal fun end() {
        if (!active) return
        save()
        working = null
        done.clear(); undone.clear()
        if (selection != null) selection = null else changed()
    }

    private fun store(layouts: Layouts) {
        // An untouched layout is not written. If it could not be read, what is stored is still there then.
        if (layouts.pad != padStore.load()) padStore.save(layouts.pad)
        if (layouts.deck != deckStore.load()) deckStore.save(layouts.deck)
        if (layouts.voice != voiceStore.load()) voiceStore.save(layouts.voice)
    }

    private companion object { const val STEPS = 100 }
}
