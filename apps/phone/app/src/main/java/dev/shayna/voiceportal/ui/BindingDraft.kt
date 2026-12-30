package dev.shayna.voiceportal.ui

import dev.shayna.voiceportal.BindingLibrary
import dev.shayna.voiceportal.BindingStep
import dev.shayna.voiceportal.Slot

/**
 * A binding while it is being changed. Nothing outside sees the changes until [result] is handed over.
 *
 * As long as the label only names the first step, such as "Esc", it changes together with that step.
 * Otherwise a button would go on saying "Esc" and send Tab. A label of the user's own stays.
 */
internal class BindingDraft(
    private val original: Slot,
    private val library: BindingLibrary,
    /** The label for keys that send only the tmux prefix. The deck keeps those in step with it. */
    private val prefixLabel: () -> String = { "Prefix" },
) {
    private val list = original.steps.toMutableList()
    val steps: List<BindingStep> get() = list

    var label: String = original.label
        set(value) { field = value; follows = named() }
    private var follows = named()

    private fun named() = label.isBlank() || list.firstOrNull()?.let { if (it == PREFIX) label == prefixLabel() else BindingWords.names(label, it) } == true
    private fun suggest(step: BindingStep) = if (step == PREFIX) prefixLabel() else BindingWords.label(step)

    /** What the label would be if the user gave none. Null without a step to name it after. */
    val suggestion: String? get() = list.firstOrNull()?.let(::suggest)?.ifEmpty { null }
    /** The user gave the button a name that has nothing to do with its first step. */
    val ownLabel: Boolean get() = !follows
    val changed: Boolean get() = label != original.label || list != original.steps
    /** One step or none, and the label takes care of itself: after choosing a key there is nothing left to do here. */
    val simple: Boolean get() = list.size <= 1 && follows

    private inline fun change(action: () -> Unit) {
        val follow = follows
        action()
        if (follow && label.isNotBlank()) suggestion?.let { label = it }
        follows = follow
    }

    fun put(index: Int, step: BindingStep) = change { list[index] = step }
    fun insert(index: Int, step: BindingStep) = change { list.add(index.coerceIn(0, list.size), step) }
    fun remove(index: Int): BindingStep { lateinit var gone: BindingStep; change { gone = list.removeAt(index) }; return gone }
    fun move(from: Int, to: Int) = change { list.add(to, list.removeAt(from)) }

    /** Several steps in place of one, or of all of them. */
    fun replace(range: IntRange, steps: List<BindingStep>) = change {
        for (i in range.reversed()) list.removeAt(i)
        list.addAll(range.first, steps)
    }

    fun reset(slot: Slot) {
        list.clear(); list += slot.steps
        label = slot.label
    }

    fun problem(index: Int): String? {
        val step = list[index]
        BindingWords.problem(step)?.let { return it }
        if (step !is BindingStep.Preset) return null
        if (library.find(step.name) == null) return "This preset does not exist any more"
        return try { library.expand(listOf(step)); null } catch (_: IllegalArgumentException) { "A preset inside this one is missing" }
    }

    /** The first thing that is in the way of saving. A label without a step is fine: some want to place a button first. */
    fun problem(): String? {
        if (list.isEmpty() && label.isBlank()) return "Add a step first, or give the button a label."
        for (i in list.indices) problem(i)?.let { return if (list.size == 1) "$it." else "Step ${i + 1}: $it." }
        return null
    }

    fun result(): Slot {
        // The prefix can get another key, and with it another name, while this is open.
        val given = if (follows && list.firstOrNull() == PREFIX) "" else label.trim()
        return Slot(given.ifEmpty { suggestion.orEmpty() }, list.toList())
    }

    companion object { val PREFIX = BindingStep.Preset("tmux.prefix") }
}

/**
 * The step that an editor works on. A new one is part of the binding from the first choice on, and one
 * that is emptied is gone, but both keep their place in the order.
 */
internal class BindingCursor(private val draft: BindingDraft, private val index: Int = draft.steps.size) {
    private var exists = index in draft.steps.indices
    val step: BindingStep? get() = if (exists) draft.steps[index] else null

    fun put(step: BindingStep) {
        if (exists) draft.put(index, step) else draft.insert(index, step)
        exists = true
    }

    fun clear() {
        if (exists) draft.remove(index)
        exists = false
    }

    /** The steps of a preset instead of the reference to it. */
    fun unfold(steps: List<BindingStep>) { if (exists) draft.replace(index..index, steps) }
}
