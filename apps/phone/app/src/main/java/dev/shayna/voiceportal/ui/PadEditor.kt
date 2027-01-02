package dev.shayna.voiceportal.ui

import kotlin.math.ceil
import kotlin.math.hypot
import kotlin.math.round

/** Place and size of a button, as parts of the trackpad. */
data class PadBox(val id: Long, val x: Float, val y: Float, val width: Float, val height: Float) {
    val right: Float get() = x + width
    val bottom: Float get() = y + height
    fun contains(x: Float, y: Float) = x >= this.x && x < right && y >= this.y && y < bottom
}

/** The grid of the trackpad: 16 steps each way, with a half step between any two. */
object PadGrid {
    const val STEPS = 16
    private const val LINES = 32

    fun snap(value: Float) = round(value * LINES) / LINES
    /** The next line at [value] or behind it. */
    fun after(value: Float) = ceil(value * LINES - .001f) / LINES
}

/** What a finger wants in edit mode. */
sealed interface PadEdit {
    data class Select(val id: Long) : PadEdit
    /** The finger lifted, and the button it moved or resized belongs here now. */
    data class Place(val box: PadBox) : PadEdit
    /** Held: choose what the button does. It is selected already. */
    data class Bind(val id: Long) : PadEdit
    /** Held where nothing is: a new button, without an id. */
    data class Create(val box: PadBox) : PadEdit
    /** A tap where nothing is. */
    data object Void : PadEdit
}

/**
 * One finger on the trackpad in edit mode. A tap selects, and taps on the same spot go down through all
 * the buttons there. Moving drags at once, and a corner of the selected button resizes it. Holding
 * binds a button, or creates one.
 *
 * It never changes the layout. It says what should change when the finger lifts, and until then
 * [moving] is where the button has to be drawn. Like [PadGestures] it starts no timers and reports in
 * [deadline] when [tick] is due. More fingers than the first are ignored.
 *
 * [holdMs] is how long a hold takes.
 */
class PadEditor(private val density: Float, private val holdMs: Long) {
    var moving: PadBox? = null
        private set
    var deadline: Long? = null
        private set

    /** The button under the finger, as it was, or null for none. */
    private var target: PadBox? = null
    /** The button that one more tap here selects. Null if a tap changes nothing. */
    private var next: Long? = null
    private var resizing = false
    private var moved = false
    private var finger: Int? = null
    private var downX = 0f
    private var downY = 0f
    private var width = 0
    private var height = 0

    /** [boxes] go from the back to the front, as they are drawn. [width] and [height] are those of the trackpad. */
    fun down(touch: PadTouch, time: Long, boxes: List<PadBox>, selected: Long?, width: Int, height: Int): List<PadEdit> {
        cancel()
        if (width <= 0 || height <= 0) return emptyList()
        this.width = width; this.height = height
        finger = touch.id; downX = touch.x; downY = touch.y
        moved = false
        deadline = time + holdMs

        val current = boxes.firstOrNull { it.id == selected }
        val here = boxes.filter { it.contains(touch.x / width, touch.y / height) }.asReversed()
        resizing = current != null && handle(current.right * width, current.bottom * height, width, height, density)
            .let { (x, y) -> hypot(touch.x - x, touch.y - y) <= HANDLE_TOUCH * density }
        // The selected button wins even if others cover it. That is the only way to move one from under them.
        target = if (resizing || current in here) current else here.firstOrNull()
        next = here.indexOf(current).takeIf { it >= 0 }?.let { here[(it + 1) % here.size].id }?.takeIf { it != selected }
        val chosen = target?.id ?: return emptyList()
        return if (chosen == selected) emptyList() else listOf(PadEdit.Select(chosen))
    }

    fun move(touch: PadTouch, time: Long): List<PadEdit> {
        val held = tick(time)
        if (touch.id != finger) return held
        val dx = touch.x - downX; val dy = touch.y - downY
        if (!moved && hypot(dx, dy) <= PadGestures.SLOP * density) return held
        moved = true; deadline = null
        val box = target ?: return held
        moving = if (resizing) resized(box, dx / width, dy / height) else shifted(box, dx / width, dy / height)
        return held
    }

    fun up(touch: PadTouch, time: Long): List<PadEdit> {
        val held = move(touch, time)
        if (touch.id != finger) return held
        val target = target; val place = moving; val next = next; val tapped = !moved
        cancel()
        return held + when {
            place != null -> if (place != target) listOf(PadEdit.Place(place)) else emptyList()
            !tapped -> emptyList()
            target == null -> listOf(PadEdit.Void)
            next != null -> listOf(PadEdit.Select(next))
            else -> emptyList()
        }
    }

    fun tick(time: Long): List<PadEdit> {
        if (time < (deadline ?: return emptyList())) return emptyList()
        val target = target
        val event = if (target != null) PadEdit.Bind(target.id) else PadEdit.Create(created(downX / width, downY / height))
        cancel()
        return listOf(event)
    }

    /** Leaves everything as it was, and does nothing until the next finger comes down. */
    fun cancel() { finger = null; target = null; next = null; moving = null; deadline = null }

    private fun shifted(box: PadBox, dx: Float, dy: Float) = box.copy(
        x = PadGrid.snap(box.x + dx).coerceIn(0f, (1 - box.width).coerceAtLeast(0f)),
        y = PadGrid.snap(box.y + dy).coerceIn(0f, (1 - box.height).coerceAtLeast(0f)))

    private fun resized(box: PadBox, dx: Float, dy: Float) = box.copy(
        width = side(box.x, box.width, dx, width), height = side(box.y, box.height, dy, height))

    /** The edge that is dragged snaps to the grid, wherever the button begins. */
    private fun side(start: Float, size: Float, by: Float, pixels: Int): Float {
        // A button that is already smaller, because the deck takes most of the screen now, may stay as it is.
        val least = minOf(SMALLEST * density / pixels, size)
        return maxOf(PadGrid.snap(start + size + by), PadGrid.after(start + least)).coerceAtMost(1f) - start
    }

    /** In the middle of the finger. Usually [NEW_WIDTH] × [NEW_HEIGHT], more on a small trackpad, so that it can be hit. */
    private fun created(x: Float, y: Float): PadBox {
        val w = PadGrid.after(SMALLEST * density / width).coerceIn(NEW_WIDTH, LARGEST_NEW)
        val h = PadGrid.after(SMALLEST * density / height).coerceIn(NEW_HEIGHT, LARGEST_NEW)
        return shifted(PadBox(0, x - w / 2, y - h / 2, w, h), 0f, 0f)
    }

    companion object {
        /** In dp. A button cannot be made smaller. */
        const val SMALLEST = 44f
        const val HANDLE_RADIUS = 11f
        private const val HANDLE_TOUCH = 24f
        private const val NEW_WIDTH = 7f / 32
        private const val NEW_HEIGHT = 4f / 32
        private const val LARGEST_NEW = 8f / 32

        /**
         * The middle of the handle of a button that ends at [right] and [bottom], all in pixels. It sits on
         * that corner, but never outside the trackpad.
         */
        fun handle(right: Float, bottom: Float, width: Int, height: Int, density: Float): Pair<Float, Float> {
            val inside = 2 * density; val radius = HANDLE_RADIUS * density
            return minOf(right - inside, width - radius) to minOf(bottom - inside, height - radius)
        }
    }
}
