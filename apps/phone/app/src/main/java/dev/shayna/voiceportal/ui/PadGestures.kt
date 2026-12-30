package dev.shayna.voiceportal.ui

import dev.shayna.voiceportal.TapMode
import kotlin.math.abs
import kotlin.math.hypot

/** Where one finger is, in pixels of the trackpad. */
data class PadTouch(val id: Int, val x: Float, val y: Float)

/** What a finger comes down on. The strip lies over the buttons, and the buttons over the surface. */
sealed interface PadTarget {
    data object Surface : PadTarget
    data object Strip : PadTarget
    data class Button(val id: Long) : PadTarget
}

/** What the fingers mean. Pointer buttons are 1 left, 2 middle, 3 right, and wheel buttons 4 up, 5 down, 6 left, 7 right. */
sealed interface PadEvent {
    /** In pixels of the trackpad, with the acceleration and without the saved speed. */
    data class Move(val dx: Float, val dy: Float) : PadEvent
    /** One step of the wheel. */
    data class Scroll(val button: Int) : PadEvent
    data class Click(val button: Int) : PadEvent
    /** An [Up] always follows, whatever happens to the touch. */
    data class Down(val button: Int) : PadEvent
    data class Up(val button: Int) : PadEvent
    /** One finger holds the left button now. Comes after its [Down], and [Dropped] after its [Up]. */
    data object Grabbed : PadEvent
    data object Dropped : PadEvent
    /** A finger is on a button of the pad. [Release] always follows, before what it leads to: [Fire], [Hold] or nothing. */
    data class Press(val id: Long) : PadEvent
    data class Release(val id: Long) : PadEvent
    data class Fire(val id: Long) : PadEvent
    data class Hold(val id: Long) : PadEvent
    /** Four fingers swiped to the left ([next]) or to the right. */
    data class Pane(val next: Boolean) : PadEvent
    /** A finger wants the pointer, and there is no computer to move it on. */
    data object NotLinked : PadEvent
}

/** How much further the pointer goes than the finger, at [speed] in dp per millisecond. */
fun pointerGain(speed: Float): Float {
    val t = ((speed - .25f) / (1.6f - .25f)).coerceIn(0f, 1f)
    return 1 + 1.6f * t * t * (3 - 2 * t)
}

/**
 * Turns fingers on the trackpad into what the computer should do, outside edit mode. It knows no views,
 * draws nothing and starts no timers: every call returns what happened, and [deadline] says when [tick]
 * has to be called because time alone will decide something.
 *
 * Each finger is one of three things. It presses a button of the pad, until it lifts or slides away. It
 * is part of the [group], which moves the pointer, scrolls or taps together. Or it rests and is
 * ignored, until the group lifts and leaves it the pointer.
 *
 * Times are those of the touch events, in milliseconds. Set [tapMode], [natural] and [linked] before a call.
 */
class PadGestures(private val density: Float, private val holdMs: Long) {
    var tapMode = TapMode.HOLD
    /** The page follows the fingers. */
    var natural = true
    var linked = true

    /** For drawing the strip. */
    val onStrip: Boolean get() = mode == Mode.STRIP

    private enum class Mode {
        NONE,
        /** It could still become anything. */
        WAITING,
        /** One finger moves the pointer. */
        POINTER,
        /** One finger moves it with the left button held. */
        GRAB,
        SCROLL, STRIP,
        /** Three fingers move the pointer with the left button held. */
        DRAG,
        PANE,
    }

    /** Everything is in dp from here on. */
    private class Finger(var x: Float, var y: Float, val downAt: Long) {
        val downX = x; val downY = y
        /** Where it was when the group last changed. */
        var fromX = x; var fromY = y
        var lastX = x; var lastY = y
        /** The button it is pressing. */
        var button: Long? = null
        /** It came down early enough to belong to the group, should it leave its button. */
        var joins = false

        fun travel() = hypot(x - downX, y - downY)
        fun place(x: Float, y: Float) { this.x = x; this.y = y }
    }

    /** All that are down, in the order in which they came. */
    private val fingers = LinkedHashMap<Int, Finger>()
    private val group = ArrayList<Finger>()
    /** False after a gesture was ended from outside or can lead to nothing. All fingers have to lift then. */
    private var listening = false
    private var mode = Mode.NONE
    /** The furthest that a finger of the group got since it last changed. */
    private var travelled = 0f
    /** The left button is down. */
    private var holding = false

    /** The group did nothing yet except rest, so lifting it now is a tap. */
    private var tap = false
    private var tapSince = 0L
    private var tapFingers = 0
    /** Only for [TapMode.TAPDRAG]. When the last tap becomes a click, unless a second touch turns it into a drag. */
    private var clickAt: Long? = null
    /** This is that second touch, and the click of the tap before it is still owed. */
    private var afterTap = false

    private val speed = Speed()
    private var axis = Axis.BOTH
    private var restX = 0f
    private var restY = 0f
    private var swiped = false

    private val out = ArrayList<PadEvent>()
    private fun emit(event: PadEvent) { out += event }
    /** The time of the call that is being worked on. */
    private var now = 0L
    private inline fun events(time: Long, work: () -> Unit): List<PadEvent> {
        now = time
        due()
        work()
        if (out.isEmpty()) return emptyList()
        return out.toList().also { out.clear() }
    }

    // ---------------------------------------------------------------- fingers

    /** [first] means that no other finger is on the trackpad. Only that starts a new gesture. */
    fun down(touch: PadTouch, target: PadTarget, time: Long, first: Boolean): List<PadEvent> = events(time) {
        if (first) { silence(); listening = true } else if (!listening) return@events
        val finger = Finger(touch.x / density, touch.y / density, time)
        fingers[touch.id] = finger
        if (first && clickAt != null) {
            clickAt = null
            if (target == PadTarget.Surface) afterTap = true else emit(PadEvent.Click(1))
        }
        finger.joins = joins()
        when {
            // The second finger of a scroll may well land on a button. One that comes later means the button.
            target is PadTarget.Button && !(finger.joins && now - group[0].downAt <= CHORD_MS) -> press(finger, target.id)
            group.isNotEmpty() -> if (finger.joins) gather(listOf(finger))
            target == PadTarget.Strip && justPressing(now).isEmpty() -> holdStrip(finger)
            else -> {
                // The same the other way round: the first finger of a scroll landed on a button.
                val others = justPressing(now).onEach(::leaveButton)
                startTap(others + finger)
                gather(others + finger)
            }
        }
    }

    /** All fingers of one touch event together. */
    fun move(touches: List<PadTouch>, time: Long): List<PadEvent> = events(time) {
        if (!listening) return@events
        for (finger in fingers.values) { finger.lastX = finger.x; finger.lastY = finger.y }
        for (touch in touches) fingers[touch.id]?.place(touch.x / density, touch.y / density)
        slideOff()
        if (group.isEmpty()) return@events
        if (!linked) return@events notLinked()
        follow()
    }

    fun up(touch: PadTouch, time: Long): List<PadEvent> = events(time) {
        val finger = fingers.remove(touch.id) ?: return@events
        // The last position only counts against a tap. It would make the pointer jump while the finger rolls off.
        finger.place(touch.x / density, touch.y / density)
        val button = finger.button
        if (button != null) {
            emit(PadEvent.Release(button))
            if (finger.travel() <= BUTTON_SLOP) emit(PadEvent.Fire(button))
        } else if (group.remove(finger)) {
            if (finger.travel() > SLOP) tap = false
            lifted()
        }
    }

    /** Ends everything: lets go of what is held, and does nothing until a first finger comes down again. */
    fun cancel(): List<PadEvent> = events(now) { silence(); clickAt = null }

    /** When to call [tick], or null if only a finger can change something. */
    val deadline: Long?
        get() {
            var next = clickAt
            fun sooner(time: Long?) { if (time != null && time < (next ?: Long.MAX_VALUE)) next = time }
            sooner(grabAt())
            for (finger in fingers.values) if (finger.button != null) sooner(finger.downAt + holdMs)
            return next
        }

    fun tick(time: Long): List<PadEvent> = events(time) {}

    private fun due() {
        while (true) {
            val at = deadline ?: return
            if (at > now) return
            when (at) {
                clickAt -> { clickAt = null; emit(PadEvent.Click(1)) }
                grabAt() -> if (linked) grab() else notLinked()
                else -> {
                    val held = fingers.values.first { it.button != null && it.downAt + holdMs == at }.button!!
                    silence()
                    emit(PadEvent.Hold(held))
                }
            }
        }
    }

    /** Lets go of everything and forgets the fingers. */
    private fun silence() {
        letGo()
        fingers.values.filter { it.button != null }.forEach(::leaveButton)
        fingers.clear(); group.clear()
        mode = Mode.NONE
        tap = false; afterTap = false
        listening = false
    }

    private fun notLinked() { silence(); emit(PadEvent.NotLinked) }

    // ---------------------------------------------------- buttons of the pad

    private fun press(finger: Finger, button: Long) { finger.button = button; emit(PadEvent.Press(button)) }
    private fun leaveButton(finger: Finger) { emit(PadEvent.Release(finger.button!!)); finger.button = null }
    /** Fingers that pressed a button moments before [time]. */
    private fun justPressing(time: Long) = fingers.values.filter { it.button != null && abs(time - it.downAt) <= CHORD_MS }

    /** A finger that slides away from its button wants the trackpad under it, and one that landed with it does too. */
    private fun slideOff() {
        val slid = fingers.values.filter { it.button != null && it.travel() > BUTTON_SLOP }
        if (slid.isEmpty()) return
        val leaving = slid.flatMap { justPressing(it.downAt) }.distinct()
        leaving.forEach(::leaveButton)
        if (group.isEmpty()) {
            startTap(leaving)
            gather(leaving)
            tap = false
        } else leaving.filter { it.joins }.let { if (it.isNotEmpty() && mode in JOINABLE) gather(it) }
    }

    // -------------------------------------------------------------- the group

    /** Whether one more finger changes what the group does. Later on it only rests, because then the first one is already on its way. */
    private fun joins() = mode in JOINABLE && group.isNotEmpty() &&
        (now - group[0].downAt <= CHORD_MS || travelled < COMMIT)

    private fun startTap(first: List<Finger>) {
        tap = true
        tapSince = first.minOf { it.downAt }
        tapFingers = 0
    }

    private fun gather(more: List<Finger>) {
        if (!linked) return notLinked()
        group += more
        tapFingers = maxOf(tapFingers, group.size)
        // A second finger after a tap is no drag, so the tap was a click of its own.
        if (group.size > 1 && afterTap) { afterTap = false; emit(PadEvent.Click(1)) }
        settle()
        // What a finger did on its button counts, so that the pointer follows it without another delay.
        for (finger in more) { finger.fromX = finger.downX; finger.fromY = finger.downY }
    }

    /** The group is another one now. Measure from here and decide again. */
    private fun settle() {
        letGo()
        for (finger in group) { finger.fromX = finger.x; finger.fromY = finger.y }
        travelled = 0f
        mode = Mode.WAITING
        speed.reset(now)
    }

    private fun holdStrip(finger: Finger) {
        if (!linked) return notLinked()
        group += finger
        settle()
        tap = false
        mode = Mode.STRIP
        startWheel(Axis.VERTICAL)
    }

    private fun letGo() {
        if (!holding) return
        holding = false
        emit(PadEvent.Up(1))
        if (mode == Mode.GRAB) emit(PadEvent.Dropped)
    }

    private fun hold() { holding = true; tap = false; afterTap = false; emit(PadEvent.Down(1)) }
    private fun grab() { mode = Mode.GRAB; hold(); emit(PadEvent.Grabbed) }

    private fun grabAt(): Long? {
        if (mode != Mode.WAITING || !tap || tapFingers != 1) return null
        return group[0].downAt + if (tapMode == TapMode.HOLD) GRAB_MS else if (afterTap) DRAG_MS else return null
    }

    /** A finger of the group is up, and no longer in it. */
    private fun lifted() {
        letGo()
        when {
            // Three fingers of a swipe are still moving when the first one lifts. They must not drag something.
            mode == Mode.PANE -> silence()
            group.isNotEmpty() -> settle()
            else -> {
                if (tap && now - tapSince < TAP_MS) tapped() else if (afterTap) emit(PadEvent.Click(1))
                tap = false; afterTap = false
                mode = Mode.NONE
                // A finger that rested so far takes over, so that two fingers can take turns.
                group += fingers.values.filter { it.button == null }
                if (group.isNotEmpty()) { tapFingers = group.size; settle() }
            }
        }
    }

    private fun tapped() {
        when (tapFingers) {
            1 -> when {
                afterTap -> repeat(2) { emit(PadEvent.Click(1)) }
                tapMode == TapMode.TAPDRAG -> clickAt = now + CLICK_MS
                else -> emit(PadEvent.Click(1))
            }
            2 -> emit(PadEvent.Click(3))
            3 -> emit(PadEvent.Click(2))
        }
    }

    // --------------------------------------------------------------- movement

    private inline fun mean(part: (Finger) -> Float): Float {
        var sum = 0f
        for (finger in group) sum += part(finger)
        return sum / group.size
    }

    private fun follow() {
        val dx = mean { it.x - it.lastX }; val dy = mean { it.y - it.lastY }
        val wayX = mean { it.x - it.fromX }; val wayY = mean { it.y - it.fromY }
        val pace = speed.add(hypot(dx, dy), now)
        for (finger in group) {
            travelled = maxOf(travelled, hypot(finger.x - finger.fromX, finger.y - finger.fromY))
            if (finger.travel() > SLOP) tap = false
        }
        if (mode == Mode.WAITING) decide(wayX, wayY, dx, dy)
        when (mode) {
            Mode.POINTER, Mode.GRAB, Mode.DRAG -> if (dx != 0f || dy != 0f) {
                val gain = pointerGain(pace) * density
                emit(PadEvent.Move(dx * gain, dy * gain))
            }
            Mode.SCROLL, Mode.STRIP -> turnWheel(dx, dy, wayX, wayY)
            Mode.PANE -> if (!swiped && abs(wayX) >= SWIPE && abs(wayX) >= 2 * abs(wayY)) {
                swiped = true
                emit(PadEvent.Pane(next = wayX < 0))
            }
            Mode.WAITING, Mode.NONE -> Unit
        }
    }

    /** What the fingers do is decided by their number, once they went far enough together. */
    private fun decide(wayX: Float, wayY: Float, dx: Float, dy: Float) {
        val way = hypot(wayX, wayY)
        when {
            group.size == 1 && way > SLOP -> if (afterTap) grab() else mode = Mode.POINTER
            group.size == 2 && way > SLOP -> {
                mode = Mode.SCROLL
                startWheel(Axis.BOTH)
                // The way until here counts too. A short flick would otherwise not turn the wheel at all.
                restX = wayX - dx; restY = wayY - dy
            }
            group.size == 3 && way > DRAG_START -> { mode = Mode.DRAG; hold() }
            group.size == 4 && way > SWIPE_START -> { mode = Mode.PANE; swiped = false }
            else -> return
        }
        tap = false
    }

    private enum class Axis { BOTH, HORIZONTAL, VERTICAL }

    private fun startWheel(axis: Axis) { this.axis = axis; restX = 0f; restY = 0f }

    private fun turnWheel(dx: Float, dy: Float, wayX: Float, wayY: Float) {
        restX += dx; restY += dy
        // The first few dp point anywhere. One step is the least that has a direction, and nothing was sent before it.
        if (axis == Axis.BOTH && hypot(wayX, wayY) >= STEP) axis = when {
            abs(wayX) >= 2 * abs(wayY) -> Axis.HORIZONTAL
            abs(wayY) >= 2 * abs(wayX) -> Axis.VERTICAL
            else -> Axis.BOTH
        }
        if (axis == Axis.VERTICAL) restX = 0f
        if (axis == Axis.HORIZONTAL) restY = 0f
        restY = steps(restY, back = 4)
        restX = steps(restX, back = 6)
    }

    /** Fingers that move down or to the right pull what came before into view. [back] is the wheel button for that. */
    private fun steps(way: Float, back: Int): Float {
        var rest = way
        while (abs(rest) >= STEP) {
            emit(PadEvent.Scroll(if ((rest > 0) == natural) back else back + 1))
            rest -= if (rest > 0) STEP else -STEP
        }
        return rest
    }

    /** The speed of the last few moments, in dp per millisecond. Single touch events are too uneven for it. */
    private class Speed {
        private var value = 0f
        private var at = 0L
        private var waiting = 0f

        fun reset(time: Long) { value = 0f; at = time; waiting = 0f }

        fun add(distance: Float, time: Long): Float {
            waiting += distance
            if (time > at) {
                val passed = (time - at).toFloat()
                value += (waiting / passed - value) * (passed / SMOOTH_MS).coerceAtMost(1f)
                at = time; waiting = 0f
            }
            return value
        }
    }

    companion object {
        /** All distances are in dp. A finger that stays within this is resting. */
        const val SLOP = 8f
        /** As far as a finger may slide on a button and still press it. */
        const val BUTTON_SLOP = 12f
        /** From here on the first finger has decided, and one more changes nothing. */
        const val COMMIT = 24f
        /** One step of the wheel. */
        const val STEP = 18f
        const val DRAG_START = 16f
        const val SWIPE_START = 24f
        const val SWIPE = 64f

        const val GRAB_MS = 320L
        /** A tap is shorter than a hold, with any number of fingers. */
        const val TAP_MS = GRAB_MS
        /** Fingers that land within this time belong together. */
        const val CHORD_MS = 150L
        /** How long a tap waits for the second touch of a drag. */
        const val CLICK_MS = 180L
        const val DRAG_MS = 300L
        private const val SMOOTH_MS = 24f

        private val JOINABLE = setOf(Mode.WAITING, Mode.POINTER, Mode.SCROLL, Mode.DRAG)
    }
}
