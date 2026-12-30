package dev.shayna.voiceportal.ui

/** Pixels, from the top left of the window. */
data class Box(val left: Int, val top: Int, val right: Int, val bottom: Int) {
    val width get() = right - left
    val height get() = bottom - top
}

/** Fixed sizes of the parts, in pixels. [bar] is 0 while the tab rail is hidden. */
data class Parts(val status: Int, val bar: Int, val column: Int, val smallestPad: Int)

/**
 * Where the parts of the screen go. Portrait: status line, pad, deck and rail on top of each other.
 * Landscape: the pad on the left, and a column on the right with the rest, next to the right thumb.
 *
 * [edges] are the widths that Android's bars, the camera and the phone keyboard take from each side.
 */
data class Arrangement(val status: Box, val pad: Box, val deck: Box, val bar: Box) {
    companion object {
        /** The most the deck may take, so that some trackpad is always left. */
        fun deckLimit(height: Int, edges: Box, parts: Parts, landscape: Boolean): Int =
            (height - edges.top - edges.bottom - parts.status - parts.bar - if (landscape) 0 else parts.smallestPad).coerceAtLeast(0)

        /** [deck] is the height the deck asked for. In landscape it always gets all there is. */
        fun of(width: Int, height: Int, edges: Box, parts: Parts, landscape: Boolean, deck: Int): Arrangement {
            val right = width - edges.right
            val bottom = height - edges.bottom
            val barTop = (bottom - parts.bar).coerceAtLeast(edges.top)
            val deckHeight = deckLimit(height, edges, parts, landscape).let { if (landscape) it else minOf(it, deck) }
            val deckTop = barTop - deckHeight
            return if (landscape) {
                // Half the screen at most, for windows that are hardly wider than the column.
                val split = maxOf(right - parts.column, (edges.left + right) / 2)
                Arrangement(
                    status = Box(split, edges.top, right, edges.top + parts.status),
                    pad = Box(edges.left, edges.top, split, maxOf(edges.top, bottom)),
                    deck = Box(split, deckTop, right, barTop),
                    bar = Box(split, barTop, right, barTop + parts.bar),
                )
            } else {
                val padTop = edges.top + parts.status
                Arrangement(
                    status = Box(edges.left, edges.top, right, padTop),
                    pad = Box(edges.left, padTop, right, maxOf(padTop, deckTop)),
                    deck = Box(edges.left, deckTop, right, barTop),
                    bar = Box(edges.left, barTop, right, barTop + parts.bar),
                )
            }
        }
    }
}
