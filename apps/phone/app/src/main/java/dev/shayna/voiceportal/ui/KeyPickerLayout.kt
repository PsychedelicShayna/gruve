package dev.shayna.voiceportal.ui

import dev.shayna.voiceportal.KeyRows

/**
 * Where the keys of one section lie, in dp from the top left.
 *
 * The keys fill the [available] width, but none gets smaller than a finger. A section that is too wide
 * for that keeps its width and scrolls sideways: the main block is two screens of a phone. The cells
 * touch each other, because the space between two keys belongs to them and not to nobody.
 */
internal class KeyPickerLayout(rows: List<List<Int>>, available: Float) {
    data class Cell(val id: Int, val left: Float, val top: Float, val right: Float, val bottom: Float)

    val width: Float
    val height: Float
    val cells: List<Cell>

    init {
        val places = KeyRows.places(rows)
        val units = places.maxOf { it.x + it.width }
        val unit = (available / units).coerceIn(Theme.TOUCH, LARGEST)
        width = units * unit
        height = places.maxOf { it.y + it.height } * ROW
        cells = places.map { Cell(it.id, it.x * unit, it.y * ROW, (it.x + it.width) * unit, (it.y + it.height) * ROW) }
    }

    companion object {
        const val ROW = 50f
        /** A wider key is no easier to hit, and its neighbours get farther away. */
        const val LARGEST = 92f
    }
}
