package dev.shayna.voiceportal

/**
 * Ctrl, Alt, Shift and Super on the phone. A tap arms one for the next key, a second tap within
 * [LOCK_MS] locks it, and a tap on one that is armed or locked turns it off.
 *
 * Masks use the wire bits: Ctrl 1, Alt 2, Shift 4, Super 8. Belongs to one thread.
 */
class ModifierLatch(private val now: () -> Long) {
    enum class State { OFF, ARMED, LOCKED }

    var armed = 0
        private set
    var locked = 0
        private set
    /** When each bit was last tapped, so that Ctrl, Alt, Ctrl in quick succession locks Ctrl. */
    private val tapped = LongArray(BITS) { NEVER }

    /** The modifiers that the next key gets. */
    val mask: Int get() = armed or locked

    /** A key that stands for several modifiers is on only while all of them are. */
    fun state(bits: Int): State = when {
        bits and mask != bits || bits == 0 -> State.OFF
        bits and locked == bits -> State.LOCKED
        else -> State.ARMED
    }

    fun tap(bits: Int) {
        require(bits in 1..15) { "Unknown modifier" }
        val time = now()
        val quick = each(bits).all { tapped[it] != NEVER && time - tapped[it] <= LOCK_MS }
        when (state(bits)) {
            State.OFF -> armed = armed or (bits and locked.inv())
            State.ARMED -> if (quick) { locked = locked or bits; armed = armed and bits.inv() } else drop(bits)
            State.LOCKED -> drop(bits)
        }
        each(bits).forEach { tapped[it] = time }
    }

    /** A modifier step inside a longer binding only switches. It is not a tap, so it never locks. */
    fun toggle(bits: Int) {
        val on = bits and mask
        drop(on)
        armed = armed or (bits and on.inv())
    }

    /** Hands out [mask] to a key or click. Armed modifiers are used up by it, locked ones stay. */
    fun consume(): Int = mask.also { armed = 0 }

    fun clear() { armed = 0; locked = 0; tapped.fill(NEVER) }

    /** A binding is worked out on a copy, and [take] applies it once the binding was sent. */
    fun copy() = ModifierLatch(now).also { it.take(this) }

    fun take(other: ModifierLatch) {
        armed = other.armed; locked = other.locked
        other.tapped.copyInto(tapped)
    }

    private fun drop(bits: Int) { armed = armed and bits.inv(); locked = locked and bits.inv() }
    private fun each(bits: Int) = (0 until BITS).filter { bits and (1 shl it) != 0 }

    companion object {
        const val LOCK_MS = 420L
        private const val BITS = 4
        private const val NEVER = Long.MIN_VALUE

        /** The physical left-hand keys for [bits], for holding a modifier around a pointer button. */
        fun keys(bits: Int): List<Int> = listOf(1 to 109, 2 to 111, 4 to 113, 8 to 115)
            .filter { bits and it.first != 0 }.map { it.second }
    }
}
