package dev.shayna.voiceportal.ui

import android.content.Context
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.InputMethodManager
import android.widget.LinearLayout
import dev.shayna.voiceportal.BindingLibrary
import dev.shayna.voiceportal.BindingStep
import dev.shayna.voiceportal.KeyMode
import dev.shayna.voiceportal.KeyRows
import dev.shayna.voiceportal.PhoneAction

/**
 * One level of the sheet for each kind of step. What is chosen there is in the draft at once, so going
 * back never loses it. Only the binding as a whole is saved or dropped.
 *
 * A list goes back by itself after a tap. Where several taps or some typing belong together, a button
 * at the bottom ends it, and that saves the binding if nothing else is left to decide.
 */
internal class BindingLevels(
    private val host: Host,
    private val draft: BindingDraft,
    /** A level is closed. The steps may have changed. */
    private val onChanged: () -> Unit,
    /** Saves the whole binding and closes everything. */
    private val onSave: () -> Unit,
    private val editPreset: (BindingLibrary.Entry, onClosed: () -> Unit) -> Unit,
    private val editPrefix: () -> Unit,
) {
    private val context: Context get() = host.context

    fun open(kind: BindingKind, cursor: BindingCursor) = when (kind) {
        BindingKind.KEY -> key(cursor)
        BindingKind.TEXT -> text(cursor)
        BindingKind.ACTION -> action(cursor)
        BindingKind.PRESET -> preset(cursor)
        BindingKind.PHONE -> phone(cursor)
        BindingKind.POINTER -> pointer(cursor)
        BindingKind.MODIFIER -> modifier(cursor)
    }

    private fun finishLabel() = if (draft.simple) "Save" else "Done"
    /** The level goes first, because the sheet under it is the one that says what is wrong if saving fails. */
    private fun finish(sheet: Sheet) {
        val save = draft.simple
        sheet.close()
        if (save) onSave()
    }

    private fun key(cursor: BindingCursor) = KeyPicker(host, "Choose a key", cursor.step as? BindingStep.Key,
        withModes = true, finishLabel = ::finishLabel, onFinish = ::finish, onClosed = onChanged, onPick = cursor::put).open()

    private fun text(cursor: BindingCursor) {
        val finish = finishButton()
        val field = Field(context, "The computer types this", "Text", Field.Kind.LINES).apply { input.minLines = 3; input.maxLines = 8 }
        fun changed(value: String) {
            if (value.isEmpty()) cursor.clear() else cursor.put(BindingStep.Text(value))
            finish.show(value.isNotEmpty())
        }
        field.text = (cursor.step as? BindingStep.Text)?.value.orEmpty()
        field.onChange = ::changed
        finish.show(field.text.isNotEmpty())
        val body = column(field, note("Modifiers that are on do not change it."))
        val sheet = Sheet("Text", body, footer = finish, onClosed = onChanged)
        finish.onPress = { finish(sheet) }
        host.openClipped(sheet)
        // There is nothing else to do here, so the keyboard comes by itself.
        field.input.post {
            if (field.input.requestFocus()) context.getSystemService(InputMethodManager::class.java).showSoftInput(field.input, 0)
        }
    }

    private fun action(cursor: BindingCursor) {
        fun name() = (cursor.step as? BindingStep.Action)?.name
        val computer = host.computers.current.ifBlank { "the computer" }
        val state = note("")
        val grid = KeyGrid(context, 2, ROW)
        val ask = FlowRow(context).apply { addView(Chip(context, "Ask now") { host.mic.check() }) }
        val finish = finishButton()
        val field = Field(context, "Name of the action", "for example lights-off", Field.Kind.CODE)
        lateinit var sheet: Sheet
        var shown: List<Any?> = emptyList()

        fun show() {
            val mic = host.mic.snapshot
            val names = mic.hostActions
            val now = listOf(names, mic.checking, name())
            if (now == shown) return
            shown = now
            grid.removeAllViews()
            names.orEmpty().forEach { offered ->
                grid.addView(tile(offered, "", offered == name()) { cursor.put(BindingStep.Action(offered)); sheet.close() })
            }
            grid.visibility = if (names.isNullOrEmpty()) View.GONE else View.VISIBLE
            state.text = when {
                !names.isNullOrEmpty() -> "What $computer offers to the phone. It decides what a name runs."
                names != null -> "No actions are set up on $computer. Add lines like input_action.NAME=[…] to the config of the receiver there, and the names appear here. You can also type a name that you are going to add."
                !host.hasComputer -> "No computer is set up yet, so its actions are not known. You can type the name of one."
                mic.checking -> "Asking $computer for its actions…"
                else -> "No answer yet from $computer about its actions. You can also type the name of one."
            }
            ask.visibility = if (names == null && !mic.checking && host.hasComputer) View.VISIBLE else View.GONE
            finish.show(name() != null)
        }
        field.text = name().orEmpty()
        field.onChange = { typed ->
            val value = typed.trim()
            if (value.isEmpty()) cursor.clear() else cursor.put(BindingStep.Action(value))
            field.error = cursor.step?.let(BindingWords::problem)
            show()
        }
        val body = column(state, grid, ask, field)
        sheet = Sheet("Host action", body, footer = finish, onClosed = onChanged)
        finish.onPress = { finish(sheet) }
        if (host.mic.snapshot.hostActions == null) host.mic.check()
        show()
        // Only the faces are told when the computer answers, so a sheet has to look by itself.
        whileAttached(body, LOOK_MS, ::show)
        host.openClipped(sheet)
    }

    private fun preset(cursor: BindingCursor) {
        val list = column()
        val name = (cursor.step as? BindingStep.Preset)?.name
        lateinit var sheet: Sheet
        fun show() {
            list.removeAllViews()
            for (entry in host.library.entries()) {
                val row = LinearLayout(context).apply { clipChildren = false }
                row.addView(tile(BindingWords.preset(entry.name), BindingWords.summary(entry.steps), entry.name == name) {
                    cursor.put(BindingStep.Preset(entry.name)); sheet.close()
                }, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.MATCH_PARENT, 1f))
                val change: (() -> Unit)? = when {
                    entry.name == "tmux.prefix" -> editPrefix
                    entry.builtIn -> null
                    else -> ({ editPreset(entry, ::show) })
                }
                if (change != null) row.addView(KeyButton(context).apply {
                    label = "Edit"; textSize = Theme.TEXT_BODY; spoken = "Edit ${BindingWords.preset(entry.name)}"; fireOnLift = true; onPress = change
                }, LinearLayout.LayoutParams(context.px(64f), ViewGroup.LayoutParams.MATCH_PARENT).apply { leftMargin = context.px(Theme.GAP) })
                list.addView(row, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, context.px(ROW)).apply { bottomMargin = context.px(Theme.GAP) })
            }
        }
        show()
        val body = column(note("A button stays linked to its preset. If you change the preset, every button that uses it changes."), list)
        if (name != null && host.library.find(name) != null) body.addView(FlowRow(context).apply {
            // It may have been edited since this opened.
            addView(Chip(context, "Use a copy of its steps instead") { host.library.find(name)?.let { cursor.unfold(it.steps) }; sheet.close() })
        })
        if (host.library.entries().all { it.builtIn }) body.addView(note("To make one of your own, add steps to a button and choose “Save as preset”."))
        // The prefix is changed in a sheet of the activity, which tells the layouts and not us.
        val listener = { show() }
        host.edit.addListener(listener)
        sheet = Sheet("Preset", body, onClosed = { host.edit.removeListener(listener); onChanged() })
        host.openClipped(sheet)
    }

    private fun phone(cursor: BindingCursor) {
        lateinit var sheet: Sheet
        val current = cursor.step?.let(PhoneAction::of)
        val grid = KeyGrid(context, 2, ROW)
        for (action in PhoneAction.entries) {
            val (label, about) = when (action) {
                PhoneAction.OPEN_KEYS -> "Open Keys" to "Your pages of keys"
                PhoneAction.OPEN_VOICE -> "Open Voice" to "Dictation and actions"
                PhoneAction.OPEN_MIC -> "Open Mic" to "Stream, mute, sources"
                PhoneAction.OPEN_MORE -> "Open More" to "Computers and settings"
                PhoneAction.TOGGLE_KEYBOARD -> "Phone keyboard" to "Show or hide it"
                PhoneAction.TOGGLE_MUTE -> "Mute the mic" to "Or unmute it"
                PhoneAction.TOGGLE_DECK -> "Fold the deck" to "Or unfold it"
                PhoneAction.OPEN_AUX -> "Open Aux" to if (host.edit.deck.auxPage >= 0) "Keys, on the page Aux" else "Keys. No page is named Aux"
                PhoneAction.SHOW_KEYBOARD -> "Show keyboard" to "And never hide it"
            }
            grid.addView(tile(label, about, action == current) { cursor.put(action.step); sheet.close() })
        }
        sheet = Sheet("Phone action", column(note("These change this phone. Nothing goes to the computer."), grid), onClosed = onChanged)
        host.openClipped(sheet)
    }

    private fun pointer(cursor: BindingCursor) {
        lateinit var sheet: Sheet
        val body = column(note("A button that is kept down stays down until another step or button lets it go."))
        for ((mode, about) in listOf(KeyMode.TAP to "Click", KeyMode.PRESS to "Press and keep down", KeyMode.RELEASE to "Let go")) {
            body.addView(SectionLabel(context, about))
            body.addView(KeyGrid(context, 3).apply {
                listOf("Left", "Middle", "Right").forEachIndexed { i, button ->
                    val step = BindingStep.Pointer(i + 1, mode)
                    addView(KeyButton(context).apply {
                        label = button; spoken = "$about, $button"; fireOnLift = true
                        if (step == cursor.step) look = Look.ARMED
                        onPress = { cursor.put(step); sheet.close() }
                    })
                }
            })
        }
        sheet = Sheet("Pointer button", body, onClosed = onChanged)
        host.openClipped(sheet)
    }

    private fun modifier(cursor: BindingCursor) {
        val finish = finishButton()
        val grid = KeyGrid(context, 4)
        fun mask() = (cursor.step as? BindingStep.Modifier)?.mask ?: 0
        fun show() {
            for (i in 0 until grid.childCount) (grid.getChildAt(i) as KeyButton).look = if (mask() and (1 shl i) != 0) Look.ARMED else Look.NORMAL
            finish.show(mask() != 0)
        }
        for (i in 0..3) grid.addView(KeyButton(context).apply {
            label = KeyRows.modifiers(1 shl i); fireOnLift = true
            onPress = {
                val mask = mask() xor (1 shl i)
                if (mask == 0) cursor.clear() else cursor.put(BindingStep.Modifier(mask))
                show()
            }
        })
        show()
        val sheet = Sheet("Modifier", column(note("Works like Ctrl, Alt, Shift and Super in the deck: a tap turns it on for the next key, two quick taps lock it. To send a single chord such as Ctrl+C, add a key instead."), grid),
            footer = finish, onClosed = onChanged)
        finish.onPress = { finish(sheet) }
        host.openClipped(sheet)
    }

    // ---------------------------------------------------------------- parts

    private fun finishButton() = KeyButton(context).apply { look = Look.PRIMARY; fireOnLift = true }
    private fun KeyButton.show(enabled: Boolean) { label = finishLabel(); isEnabled = enabled }

    private fun note(text: String) = words(context, text).apply { setPadding(px(2f), px(2f), px(2f), px(10f)) }

    private fun tile(text: String, about: String, on: Boolean, action: () -> Unit) = KeyButton(context, Shape.TILE).apply {
        label = text; sub = about; fireOnLift = true; onPress = action
        if (on) look = Look.ARMED
    }

    private fun column(vararg views: View) = LinearLayout(context).apply {
        orientation = LinearLayout.VERTICAL
        clipChildren = false
        for (view in views) addView(view, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT))
    }

    /** Calls [look] every [period] milliseconds for as long as [view] is on the screen. */
    private fun whileAttached(view: View, period: Long, look: () -> Unit) = view.addOnAttachStateChangeListener(object : View.OnAttachStateChangeListener {
        private val again = object : Runnable { override fun run() { look(); view.postDelayed(this, period) } }
        override fun onViewAttachedToWindow(v: View) { view.postDelayed(again, period) }
        override fun onViewDetachedFromWindow(v: View) { view.removeCallbacks(again) }
    })

    private companion object {
        const val ROW = 54f
        const val LOOK_MS = 400L
    }
}
