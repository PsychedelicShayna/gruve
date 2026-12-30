package dev.shayna.voiceportal.ui

import android.annotation.SuppressLint
import android.content.Context
import android.text.SpannableStringBuilder
import android.text.Spanned
import android.text.style.TypefaceSpan
import android.view.View
import android.view.ViewGroup
import android.widget.LinearLayout
import dev.shayna.voiceportal.BindingStep
import dev.shayna.voiceportal.FaceId
import dev.shayna.voiceportal.KeyRepeat
import dev.shayna.voiceportal.MicSnapshot
import dev.shayna.voiceportal.Phrase
import dev.shayna.voiceportal.Slot
import dev.shayna.voiceportal.VoiceStore

/**
 * The phone as GRUVE's remote control. It offers three kinds of things, and only ones that work:
 *
 * - Tiles that send a key the computer already listens to, from [EditSession.voice]. They are
 *   ordinary bindings: every one can be rebound, removed and joined by others in edit mode.
 * - One tile for every action the computer says it has, from [MicSnapshot.hostActions]. MainActivity
 *   keeps asking for those while this face is on the screen.
 * - Phrases to say. The microphone carries them, so the chips only explain and can be edited.
 *
 * The phone cannot know whether a dictation runs, so no tile looks as if it did.
 */
class VoiceFace(private val host: Host) : Face {
    override val id = FaceId.VOICE
    override val title get() = host.computers.current.let { if (it.isEmpty()) "Voice" else "Voice · $it" }

    private val row = VoiceRow(host.context)
    override val primary: View = row

    private val gruve = KeyGrid(host.context, 2, Theme.TILE_HEIGHT)
    private val gruveTitle = SectionLabel(host.context, "GRUVE")
    private val media = KeyGrid(host.context, 5)
    private val mediaTitle = SectionLabel(host.context, "Media")
    private val actions = KeyGrid(host.context, 2, Theme.TILE_HEIGHT)
    private val actionsTitle = SectionLabel(host.context, "")
    private val noActions = words(host.context, size = Theme.TEXT_CHIP).apply { setPadding(px(2f), 0, px(2f), px(4f)) }
    private val phrases = FlowRow(host.context)
    private val phrasesTitle = SectionLabel(host.context, "")

    override val more: View = LinearLayout(host.context).apply {
        orientation = LinearLayout.VERTICAL
        clipChildren = false; clipToPadding = false
        for (part in listOf(gruveTitle, gruve, mediaTitle, media, actionsTitle, noActions, actions, phrasesTitle, phrases))
            addView(part, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT))
    }

    private val defaults by lazy { VoiceStore(host.prefs).defaults() }

    override fun refresh() {
        val voice = host.edit.voice
        // More tiles than these would make the ones that are used most too small.
        fill(row, VoiceGroup.PRIMARY, voice.primary, adds = voice.primary.size < MOST_PRIMARY)
        row.adds = host.editing && voice.primary.size < MOST_PRIMARY
        fill(gruve, VoiceGroup.GRUVE, voice.gruve)
        fill(media, VoiceGroup.MEDIA, voice.media, Shape.KEY)
        media.columns = media.childCount.coerceIn(4, 6)
        gruveTitle.shown = gruve.childCount > 0
        mediaTitle.shown = media.childCount > 0
        showPhrases(voice.phrases)
        onMicChanged(host.mic.snapshot)
    }

    /** Puts one tile for each binding into [place], and in edit mode one more for a new binding. */
    private fun fill(place: ViewGroup, group: VoiceGroup, slots: List<Slot>, shape: Shape = Shape.TILE, adds: Boolean = true) {
        val count = slots.size + if (host.editing && adds) 1 else 0
        while (place.childCount > count) place.removeViewAt(place.childCount - 1)
        while (place.childCount < count) place.addView(VoiceTile(host, shape))
        for (i in 0 until count) {
            val slot = slots.getOrNull(i)
            val main = group == VoiceGroup.PRIMARY && i == 0
            (place.getChildAt(i) as VoiceTile).show(slot, Selection.Voice(group, i),
                sub = when {
                    shape == Shape.KEY -> ""
                    slot == null -> "add"
                    main && slot == defaults.primary.first() -> "${voiceTileNote(slot)} · start or stop"
                    else -> voiceTileNote(slot)
                },
                look = if (main) Look.PRIMARY else Look.NORMAL)
        }
    }

    override fun onRemoteChanged() {
        for (place in listOf(row, gruve, media)) for (i in 0 until place.childCount) (place.getChildAt(i) as VoiceTile).update()
    }

    // -------------------------------------------------- actions of the computer

    override fun onMicChanged(mic: MicSnapshot) {
        val names = mic.hostActions.orEmpty()
        val computer = mic.computer.ifEmpty { "your PC" }
        actionsTitle.text = "On $computer"
        while (actions.childCount > names.size) actions.removeViewAt(actions.childCount - 1)
        while (actions.childCount < names.size) actions.addView(KeyButton(host.context, Shape.TILE).apply { fireOnLift = true })
        names.forEachIndexed { i, name ->
            (actions.getChildAt(i) as KeyButton).apply {
                label = name
                sub = "runs on $computer"
                // It belongs to the computer and not to the layout, so there is nothing to edit.
                isEnabled = !host.editing
                onPress = { host.fire(Slot(name, listOf(BindingStep.Action(name)))) }
            }
        }
        noActions.shown = names.isEmpty()
        if (names.isEmpty()) explainActions(when {
            !mic.configured -> "Pair a computer to see the actions it offers."
            mic.hostActions == null -> "$computer has not said yet which actions it offers."
            else -> null
        }, computer)
    }

    private fun explainActions(reason: String?, computer: String) {
        val text: CharSequence = reason ?: SpannableStringBuilder("No actions are set up on $computer. Add lines like ").apply {
            append("input_action.NAME=[\"/path/to/program\"]", TypefaceSpan("monospace"), Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            append(" to the config of its receiver and restart it. Each one then shows up here as a button.")
        }
        // Twice a second, and a new text means a new layout.
        if (text.toString() != noActions.text.toString()) noActions.text = text
    }

    // ------------------------------------------------------------------ phrases

    private fun showPhrases(list: List<Phrase>) {
        val editing = host.editing
        phrasesTitle.text = if (editing) "Say it · tap one to change it" else "Say it · the microphone carries it"
        val count = list.size + 1
        while (phrases.childCount > count) phrases.removeViewAt(phrases.childCount - 1)
        while (phrases.childCount < count) phrases.addView(Chip(host.context))
        list.forEachIndexed { i, phrase ->
            (phrases.getChildAt(i) as Chip).apply {
                label = "“${phrase.text}”"
                spoken = null
                onPress = { if (host.editing) editPhrase(host, i) else host.toast(explain(phrase)) }
                onHold = { editPhrase(host, i) }
            }
        }
        (phrases.getChildAt(list.size) as Chip).apply {
            label = "+"
            spoken = "Add a phrase"
            onPress = { editPhrase(host, null) }
            onHold = null
        }
    }

    private fun explain(phrase: Phrase) =
        "Say “${phrase.text}”" + if (phrase.meaning.isBlank()) ". The app sends nothing by itself." else ": ${phrase.meaning.replaceFirstChar { it.lowercaseChar() }}."

    private companion object {
        const val MOST_PRIMARY = 4
    }
}

private var View.shown: Boolean
    get() = visibility == View.VISIBLE
    set(value) { visibility = if (value) View.VISIBLE else View.GONE }

/**
 * A tile of this face. It fires when the finger lifts and not when it comes down: the tiles lie in an
 * area that scrolls, and brushing the bottom row must not end a dictation. Holding opens edit mode,
 * or repeats a binding that repeats, such as the volume.
 */
@SuppressLint("ViewConstructor")
private class VoiceTile(private val host: Host, shape: Shape) : SlotKey(host, shape) {
    init {
        fireOnLift = true
        val tapped = onPress
        onPress = {
            tapped?.invoke()
            // There is nothing to select about a tile that does not exist yet, so ask right away what it should do.
            if (host.editing && slot == null) place?.let(host::editBinding)
        }
        onHold = ::hold
    }

    override fun canHold() = host.editing || slot != null

    private fun hold() {
        val slot = slot; val place = place ?: return
        when {
            host.editing -> host.editBinding(place)
            slot != null && KeyRepeat.repeats(slot, host.remote.modifiers) -> host.press(slot)
            else -> host.startEditing(place)
        }
    }
}

/** The bottom row, see [voiceRow]. */
private class VoiceRow(context: Context) : ViewGroup(context) {
    /** The last tile is the one for adding. */
    var adds = false
        set(value) { if (field != value) { field = value; requestLayout() } }

    init { clipChildren = false; clipToPadding = false }

    private fun cells(width: Int) = voiceRow(width, childCount - if (adds) 1 else 0, px(Theme.GAP), px(APART), if (adds) px(Theme.TOUCH) else 0)

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val width = MeasureSpec.getSize(widthMeasureSpec)
        val height = if (childCount == 0) 0 else px(Theme.TILE_HEIGHT)
        cells(width).forEachIndexed { i, cell ->
            getChildAt(i).measure(MeasureSpec.makeMeasureSpec(cell.width, MeasureSpec.EXACTLY), MeasureSpec.makeMeasureSpec(height, MeasureSpec.EXACTLY))
        }
        setMeasuredDimension(width, height)
    }

    override fun onLayout(changed: Boolean, l: Int, t: Int, r: Int, b: Int) =
        cells(r - l).forEachIndexed { i, cell -> getChildAt(i).layout(cell.left, 0, cell.right, b - t) }

    private companion object { const val APART = 18f }
}
