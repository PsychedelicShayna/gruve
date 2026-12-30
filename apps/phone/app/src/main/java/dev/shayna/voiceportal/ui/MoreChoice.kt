package dev.shayna.voiceportal.ui

import android.content.Context

/**
 * Chips of which exactly one is on, for a setting with a few values. [chosen] reads it and [choose]
 * writes it. It keeps nothing itself, so [refresh] is all it takes after a change from elsewhere.
 */
internal class MoreChoice<T>(context: Context, options: List<Pair<T, String>>, private val chosen: () -> T?, choose: (T) -> Unit) {
    private val chips = options.map { (value, name) -> value to Chip(context, name) { choose(value); refresh() } }
    val view = FlowRow(context).apply { chips.forEach { (_, chip) -> addView(chip) } }

    init { refresh() }

    fun refresh() {
        val value = chosen()
        chips.forEach { (option, chip) -> chip.on = option == value }
    }
}
