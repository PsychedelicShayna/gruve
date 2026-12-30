package dev.shayna.voiceportal.ui

import android.content.Context
import android.view.View
import android.view.ViewGroup
import android.widget.LinearLayout
import dev.shayna.voiceportal.BindingLibrary
import dev.shayna.voiceportal.BindingStep
import dev.shayna.voiceportal.Slot

/**
 * Edits the label and steps of one binding. Everything about the request is in [BindingRequest]. It
 * opens its levels with [Host.openSheet] and calls [BindingRequest.onResult] once, when the user is done.
 * [Host.library] has the presets, [Host.mic] the names of the host actions.
 */
object BindingSheet {
    fun open(host: Host, request: BindingRequest) =
        if (request.keyOnly) openKey(host, request)
        else BindingEditor(host, request.title, request.slot, request.reset, request.onRemove, onResult = request.onResult).open()

    /** One key and nothing else. The picker itself is the sheet then. */
    private fun openKey(host: Host, request: BindingRequest) {
        val slot = request.slot.copy(steps = request.slot.steps.filterIsInstance<BindingStep.Key>().take(1))
        val draft = BindingDraft(slot, host.library)
        val cursor = BindingCursor(draft, 0)
        fun save(sheet: Sheet) { sheet.close(); request.onResult(draft.result()) }
        KeyPicker(host, request.title, cursor.step as? BindingStep.Key,
            default = request.reset?.steps?.singleOrNull() as? BindingStep.Key,
            finishLabel = { "Save" },
            onFinish = ::save,
            mayLeave = { sheet -> !draft.changed || false.also { host.askToSave(sheet, ::save) } },
            onPick = cursor::put).open()
    }
}

/** For leaving with changes: one brush beside the sheet should not cost a binding of six steps. */
private fun Host.askToSave(sheet: Sheet, save: (Sheet) -> Unit) {
    lateinit var question: Sheet
    fun answer(text: String, look: Look, action: () -> Unit) = KeyButton(context).apply {
        label = text; this.look = look; fireOnLift = true; onPress = { question.close(); action() }
    }
    val answers = KeyGrid(context, 2).apply {
        addView(answer("Discard", Look.DANGER, sheet::close))
        addView(answer("Save", Look.PRIMARY) { save(sheet) })
    }
    question = Sheet("Save the changes?", words(context, "This binding was changed and is not saved yet.", 14f, Theme.INK), footer = answers)
    openClipped(question)
}

/**
 * [Host.openSheet] for a body that can be longer than the screen. A level of [SheetStack] does not clip
 * its children, so without this the end of the body shows around and under the footer.
 */
internal fun Host.openClipped(sheet: Sheet) {
    openSheet(sheet)
    (sheet.level as? ViewGroup)?.clipChildren = true
}

/** The sheet for one binding, or for the steps of a preset, which has no label of its own. */
internal class BindingEditor(
    private val host: Host,
    title: String,
    slot: Slot,
    private val reset: Slot? = null,
    private val onRemove: (() -> Unit)? = null,
    private val forPreset: Boolean = false,
    onClosed: () -> Unit = {},
    /** Runs before the sheet closes. A returned sentence says why it cannot be saved, and keeps it open. */
    private val check: (Slot) -> String? = { null },
    private val onResult: (Slot) -> Unit = {},
) {
    private val context: Context = host.context
    private val draft = BindingDraft(slot, host.library) { host.edit.deck.prefix.label }
    private val levels = BindingLevels(host, draft, onChanged = ::draw, onSave = ::save, editPreset = ::editPreset, editPrefix = ::editPrefix)
    /** The step that was removed last and where it was. */
    private var removed: Pair<Int, BindingStep>? = null

    private val label = Field(context, "Label").apply { text = draft.label; onChange = { draft.label = it; drawMore() } }
    private val stepsLabel = SectionLabel(context, "Steps")
    private val steps = BindingSteps(context,
        onEdit = { index -> BindingKind.of(draft.steps[index])?.let { levels.open(it, BindingCursor(draft, index)) } ?: tell(BindingWords.kind(draft.steps[index])) },
        onRemove = { index -> removed = index to draft.remove(index); draw() },
        onMove = { from, to -> draft.move(from, to); draw() })
    private val addLabel = SectionLabel(context, "Add a step")
    private val add = FlowRow(context).apply {
        for (kind in BindingKind.entries) addView(Chip(context, kind.label) { levels.open(kind, BindingCursor(draft)) })
    }
    private val moreLabel = SectionLabel(context, "More")
    private val more = FlowRow(context)
    private val problem = words(context, "", Theme.TEXT_BODY, Theme.RED_TEXT).apply {
        setPadding(px(2f), 0, px(2f), px(8f))
        visibility = View.GONE
        accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
    }
    private val saveButton = KeyButton(context).apply { label = "Save"; look = Look.PRIMARY; fireOnLift = true; onPress = ::save }

    private val sheet = Sheet(title,
        body = column(
            if (forPreset) words(context, "Every button that uses this preset changes with it.") else label,
            stepsLabel, steps, addLabel, add, moreLabel, more),
        footer = column(problem, saveButton),
        mayLeave = { sheet -> !draft.changed || false.also { host.askToSave(sheet) { save() } } },
        onClosed = onClosed)

    fun open() { draw(); host.openClipped(sheet) }

    private fun column(vararg views: View) = LinearLayout(context).apply {
        orientation = LinearLayout.VERTICAL
        clipChildren = false
        for (view in views) addView(view, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT))
    }

    /** Null hides the sentence above the button. */
    private fun tell(text: String?) {
        problem.text = text
        problem.visibility = if (text == null) View.GONE else View.VISIBLE
    }

    private fun draw() {
        steps.show(draft.steps.mapIndexed { i, step -> BindingSteps.Row(BindingWords.title(step), BindingWords.kind(step), draft.problem(i)) })
        val empty = draft.steps.isEmpty()
        for (view in listOf(stepsLabel, steps)) view.visibility = if (empty) View.GONE else View.VISIBLE
        addLabel.text = if (empty) "What it does" else "Add a step"
        if (label.text != draft.label) label.text = draft.label
        tell(null)
        drawMore()
    }

    /** The label hint and the chips at the end, which also depend on the label. */
    private fun drawMore() {
        val suggestion = draft.suggestion
        label.input.hint = suggestion ?: "What the button says"
        more.removeAllViews()
        fun chip(text: String, look: Look = Look.NORMAL, action: () -> Unit) = more.addView(Chip(context, text, action).apply { this.look = look })

        removed?.let { (index, step) ->
            chip("Put back ${BindingWords.title(step).take(24)}") { removed = null; draft.insert(index, step); draw() }
        }
        if (!forPreset && draft.ownLabel && suggestion != null && suggestion != draft.label)
            chip("Label it “$suggestion”") { draft.label = suggestion; draw() }
        if (draft.steps.singleOrNull() == BindingDraft.PREFIX) chip("Change the tmux prefix", action = ::editPrefix)
        if (!forPreset && draft.steps.isNotEmpty() && draft.steps.singleOrNull() !is BindingStep.Preset) chip("Save as preset", action = ::saveAsPreset)
        if (reset != null && (reset.steps != draft.steps || reset.label != draft.label)) chip("Reset to default") { removed = null; draft.reset(reset); draw() }
        if (onRemove != null) chip("Remove", Look.DANGER, ::remove)
        moreLabel.visibility = if (more.childCount == 0) View.GONE else View.VISIBLE
    }

    private fun save() {
        val slot = draft.result()
        (draft.problem() ?: check(slot))?.let { return tell(it) }
        sheet.close()
        onResult(slot)
    }

    private fun remove() {
        fun now() { sheet.close(); onRemove?.invoke() }
        // Edit mode can undo it.
        if (host.editing) now() else host.ask("Remove this button?", "This cannot be undone.", "Remove", Look.DANGER, ::now)
    }

    private fun editPrefix() {
        // That renames the keys that send only the prefix, and this may be one of them. So an untouched sheet makes way.
        if (!draft.changed) sheet.close()
        host.editBinding(Selection.Setting.TMUX_PREFIX)
    }

    private fun editPreset(entry: BindingLibrary.Entry, onClosed: () -> Unit) =
        BindingEditor(host, "Preset “${entry.name}”", Slot(entry.name, entry.steps), forPreset = true, onClosed = onClosed,
            check = { slot -> if (slot.steps.isEmpty()) "Add a step first." else store(entry.name, slot.steps) }).open()

    /** Null if it worked. */
    private fun store(name: String, steps: List<BindingStep>): String? = try {
        host.library.save(name, steps)
        null
    } catch (error: IllegalArgumentException) {
        if (error.message.orEmpty().startsWith("Preset cycle")) "The preset would run itself. Remove the step that leads back to it."
        else "This preset cannot be saved: ${error.message}."
    } catch (_: IllegalStateException) { "The phone could not store the preset." }

    private fun saveAsPreset() {
        draft.problem()?.let { return tell(it) }
        val name = Field(context, "Name of the preset", kind = Field.Kind.TEXT).apply {
            text = draft.result().label
            // Field looks at the error of its EditText here, so it does not clear its own.
            onChange = { error = null }
        }
        val button = KeyButton(context).apply { label = "Save preset"; look = Look.PRIMARY; fireOnLift = true }
        val level = Sheet("Save as preset",
            column(name, words(context, "Other buttons can use the preset too. If you change it later, all of them change.").apply { setPadding(px(2f), px(8f), px(2f), 0) }),
            footer = button)
        button.onPress = press@{
            val chosen = name.text.trim()
            val wrong = when {
                chosen.isEmpty() -> "Give it a name."
                chosen.startsWith("tmux.") -> "Names that begin with “tmux.” belong to the built-in presets."
                host.library.find(chosen) != null -> "There is already a preset with this name. Choose another one."
                else -> store(chosen, draft.steps.toList())
            }
            if (wrong != null) return@press name.complain(wrong)
            draft.replace(draft.steps.indices, listOf(BindingStep.Preset(chosen)))
            removed = null
            level.close()
            draw()
        }
        host.openClipped(level)
    }
}
