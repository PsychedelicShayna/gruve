import dev.shayna.voiceportal.Detent.CLOSED
import dev.shayna.voiceportal.Detent.OPEN
import dev.shayna.voiceportal.Detent.PEEK
import dev.shayna.voiceportal.ui.Axis
import dev.shayna.voiceportal.ui.DeckHeights
import dev.shayna.voiceportal.ui.cellAt
import dev.shayna.voiceportal.ui.dragAxis
import dev.shayna.voiceportal.ui.pageStep
import dev.shayna.voiceportal.ui.swapped

private fun <T> same(expected: T, actual: T) = check(expected == actual) { "expected $expected, got $actual" }

/** The bottom row with its gap, and three rows of keys. */
private val deck = DeckHeights(primary = 56, more = 168)

private fun resting() {
    same(listOf(0, 56, 224), listOf(CLOSED, PEEK, OPEN).map(deck::of))
    same(listOf(0f, 100f, 224f), listOf(-40f, 100f, 900f).map(deck::within))

    same(CLOSED, deck.nearest(0f))
    same(CLOSED, deck.nearest(27f))
    same(PEEK, deck.nearest(28f))
    same(PEEK, deck.nearest(114f))
    same(OPEN, deck.nearest(115f))
    same(OPEN, deck.nearest(224f))
    // Every resting height leads to itself, or a tap with a shaky finger would move the deck.
    for (detent in listOf(CLOSED, PEEK, OPEN)) same(detent, deck.nearest(deck.of(detent).toFloat()))
}

private fun letGo() {
    // Slowly: only the height counts, wherever it began.
    for (from in listOf(CLOSED, PEEK, OPEN)) {
        same(PEEK, deck.landing(from, 60f, 0f))
        same(PEEK, deck.landing(from, 60f, 440f))
        same(OPEN, deck.landing(from, 200f, -440f))
    }

    // A flick goes one step, also if it hardly moved the deck.
    same(PEEK, deck.landing(CLOSED, 12f, 900f))
    same(OPEN, deck.landing(PEEK, 60f, 900f))
    same(PEEK, deck.landing(OPEN, 220f, -900f))
    same(CLOSED, deck.landing(PEEK, 50f, -900f))
    // Not two, even when the finger went a little past the bottom row.
    same(PEEK, deck.landing(CLOSED, 90f, 900f))

    // The deck never jumps against the flick, however far the finger went before.
    same(OPEN, deck.landing(CLOSED, 180f, 900f))
    same(CLOSED, deck.landing(OPEN, 10f, -900f))
    // First the other way: pulled up from the bottom row, then flicked back down.
    same(PEEK, deck.landing(PEEK, 200f, -900f))
    same(PEEK, deck.landing(PEEK, 5f, 900f))

    // There is nothing beyond the ends.
    same(OPEN, deck.landing(OPEN, 224f, 900f))
    same(CLOSED, deck.landing(CLOSED, 0f, -900f))

    // A face without anything above its bottom row, and one that was not measured yet.
    same(56, DeckHeights(56, 0).of(OPEN))
    same(CLOSED, DeckHeights(56, 0).landing(PEEK, 20f, -900f))
    DeckHeights(0, 0).landing(PEEK, 0f, 0f)
}

private fun grabber() {
    same(null, dragAxis(3f, -5f, 8f))
    same(Axis.UPRIGHT, dragAxis(3f, -12f, 8f))
    same(Axis.UPRIGHT, dragAxis(10f, 9f, 8f))
    same(Axis.SIDEWAYS, dragAxis(-14f, 6f, 8f))

    // To the left brings the next page.
    same(1, pageStep(-40f, 0f))
    same(-1, pageStep(40f, 100f))
    same(0, pageStep(-20f, -100f))
    same(1, pageStep(-12f, -900f))
    same(-1, pageStep(12f, 900f))
    same(0, pageStep(-80f, 900f))
    same(0, pageStep(0f, 900f))
}

private fun cells() {
    // Four columns in 340: keys of 80 or 81 with gaps of 6, as KeyGrid places them.
    val width = 340; val row = 50; val gap = 6; val columns = 4; val count = 12
    fun at(x: Float, y: Float) = cellAt(x, y, width, row, gap, columns, count)
    for (i in 0 until count) {
        val left = i % columns * (width + gap) / columns
        val right = (i % columns + 1) * (width + gap) / columns - gap
        val top = i / columns * (row + gap)
        same(i, at(left + 1f, top + 1f)); same(i, at(right - 1f, top + row - 1f))
        same(i, at((left + right) / 2f, top + row / 2f))
    }
    // The gap is shared, and there is no point without a key.
    same(0, at(82f, 20f)); same(1, at(85f, 20f))
    same(1, at(100f, 52f)); same(5, at(100f, 54f))
    same(0, at(-30f, -30f)); same(11, at(900f, 900f)); same(3, at(900f, 10f))
    // A last row that is not full.
    same(4, cellAt(330f, 80f, width, row, gap, columns, 5))
    same(0, cellAt(10f, 10f, 0, row, gap, columns, 0))

    val keys = listOf("a", null, "c")
    same(listOf("c", null, "a"), keys.swapped(0, 2))
    same(listOf(null, "a", "c"), keys.swapped(0, 1))
    same(keys, keys.swapped(1, 1))
}

fun main() {
    resting(); letGo(); grabber(); cells()
    println("deck heights, flicks, page swipes and places: ok")
}
