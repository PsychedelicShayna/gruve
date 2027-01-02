package dev.shayna.voiceportal

/**
 * Pointer motion and wheel clicks that wait until the connection has room. Motion adds up, so a slow
 * network makes the pointer jump further instead of lag behind. Belongs to one thread.
 */
internal class MotionBuffer {
    private var dx = 0f
    private var dy = 0f
    /** Clicks waiting per X11 button: 4 up, 5 down, 6 left, 7 right. */
    private val wheel = IntArray(8)

    val waiting: Boolean get() = dx.toInt() != 0 || dy.toInt() != 0 || wheel.any { it > 0 }

    fun move(x: Float, y: Float) {
        // A speed worked out over no time at all is not a number, and would stay in the sum for good.
        if (!x.isFinite() || !y.isFinite()) return
        dx += x; dy += y
    }

    /** One step. The opposite direction cancels what has not been sent yet instead of queueing behind it. */
    fun scroll(button: Int) {
        require(button in 4..7) { "Not a wheel button" }
        val opposite = button xor 1
        if (wheel[opposite] > 0) wheel[opposite]-- else wheel[button] = (wheel[button] + 1).coerceAtMost(WHEEL_CAP)
    }

    /** The next piece of motion, at most what one message holds, or null if there is no whole pixel. */
    fun takeMove(): Pair<Int, Int>? {
        val x = part(dx); val y = part(dy)
        if (x == 0 && y == 0) return null
        dx -= x; dy -= y
        return x to y
    }

    /** Offers motion, then wheel clicks, until one is refused. What was refused stays. True if something waits. */
    fun drain(move: (Int, Int) -> Boolean, click: (Int) -> Boolean): Boolean {
        while (true) {
            val x = part(dx); val y = part(dy)
            if (x != 0 || y != 0) {
                if (!move(x, y)) break
                dx -= x; dy -= y
                continue
            }
            val button = (4..7).firstOrNull { wheel[it] > 0 } ?: break
            if (!click(button)) break
            wheel[button]--
        }
        return waiting
    }

    fun clear() { dx = 0f; dy = 0f; wheel.fill(0) }

    private fun part(value: Float) = value.toInt().coerceIn(-MOVE_LIMIT, MOVE_LIMIT)

    companion object {
        const val MOVE_LIMIT = 2048
        const val WHEEL_CAP = 48
    }
}
