package dev.shayna.voiceportal.ui

import dev.shayna.voiceportal.Detent
import kotlin.math.abs
import kotlin.math.hypot

/**
 * What the deck shows under its grabber, in pixels: nothing, the bottom row, or [more] on top of it.
 * A finger can pull it to any height from 0 to both together. It comes to rest at three of them.
 *
 * This file knows no views, so that protocol-test can check it.
 */
data class DeckHeights(val primary: Int, val more: Int) {
    fun of(detent: Detent): Int = when (detent) {
        Detent.CLOSED -> 0
        Detent.PEEK -> primary
        Detent.OPEN -> primary + more
    }

    /** The finger can leave the range of the deck. The deck cannot. */
    fun within(height: Float): Float = height.coerceIn(0f, (primary + more).toFloat())

    /** Where the deck comes to rest if it is let go at [height] without a flick. */
    fun nearest(height: Float): Detent = when {
        height < primary * FOLD_AT -> Detent.CLOSED
        height < primary + more * OPEN_AT -> Detent.PEEK
        else -> Detent.OPEN
    }

    /**
     * Where the deck goes when the finger lifts. [speed] is in dp per second, and up is positive.
     *
     * A flick goes one step in its direction from where the drag began. If the finger has already
     * carried the deck further than that, the deck stays there and is not pulled back. If the finger
     * went the other way first, the step counts from there.
     */
    fun landing(from: Detent, height: Float, speed: Float): Detent {
        val here = nearest(height)
        return when {
            speed >= FLICK -> maxOf(here, minOf(from, here).step(1))
            speed <= -FLICK -> minOf(here, maxOf(from, here).step(-1))
            else -> here
        }
    }

    private fun Detent.step(by: Int) = Detent.entries[(ordinal + by).coerceIn(Detent.entries.indices)]

    companion object {
        /** In dp per second. Slower than this, the height decides. */
        const val FLICK = 450f
        private const val FOLD_AT = .5f
        private const val OPEN_AT = .35f
    }
}

enum class Axis { SIDEWAYS, UPRIGHT }

/** Which way a finger goes on the grabber. Null until it has gone [slop]. A slanted drag counts as up or down. */
fun dragAxis(dx: Float, dy: Float, slop: Float): Axis? = when {
    hypot(dx, dy) < slop -> null
    abs(dx) > abs(dy) * 1.3f -> Axis.SIDEWAYS
    else -> Axis.UPRIGHT
}

/** The page that a swipe asks for: 1 for the next one, which comes from the right. 0 if it was not far or fast enough. In dp and dp per second. */
fun pageStep(dx: Float, speed: Float): Int {
    val next = if (dx < 0) 1 else -1
    return when {
        // Turned around before it lifted: the user has changed their mind.
        abs(speed) >= DeckHeights.FLICK && speed * dx < 0 -> 0
        abs(dx) >= FAR || (abs(speed) >= DeckHeights.FLICK && dx != 0f) -> next
        else -> 0
    }
}

private const val FAR = 30f

/**
 * The place in a [KeyGrid] at a point. Half of every gap belongs to the key on each side of it, and a
 * point outside belongs to the nearest place. [row] is the height of a key.
 */
fun cellAt(x: Float, y: Float, width: Int, row: Int, gap: Int, columns: Int, count: Int): Int {
    val lines = (count + columns - 1) / columns
    val line = ((y + gap / 2f) / (row + gap)).toInt().coerceIn(0, (lines - 1).coerceAtLeast(0))
    val column = ((x + gap / 2f) * columns / (width + gap).coerceAtLeast(1)).toInt().coerceIn(0, columns - 1)
    return (line * columns + column).coerceIn(0, (count - 1).coerceAtLeast(0))
}

/** Two places trade what is in them. The others keep theirs, so that fingers find them where they were. */
fun <T> List<T>.swapped(a: Int, b: Int): List<T> = toMutableList().also { it[a] = this[b]; it[b] = this[a] }
