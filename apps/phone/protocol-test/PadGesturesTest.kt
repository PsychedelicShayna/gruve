import dev.shayna.voiceportal.TapMode
import dev.shayna.voiceportal.ui.PadEvent
import dev.shayna.voiceportal.ui.PadEvent.Click
import dev.shayna.voiceportal.ui.PadEvent.Down
import dev.shayna.voiceportal.ui.PadEvent.Dropped
import dev.shayna.voiceportal.ui.PadEvent.Fire
import dev.shayna.voiceportal.ui.PadEvent.Grabbed
import dev.shayna.voiceportal.ui.PadEvent.Hold
import dev.shayna.voiceportal.ui.PadEvent.Move
import dev.shayna.voiceportal.ui.PadEvent.NotLinked
import dev.shayna.voiceportal.ui.PadEvent.Pane
import dev.shayna.voiceportal.ui.PadEvent.Press
import dev.shayna.voiceportal.ui.PadEvent.Release
import dev.shayna.voiceportal.ui.PadEvent.Scroll
import dev.shayna.voiceportal.ui.PadEvent.Up
import dev.shayna.voiceportal.ui.PadGestures
import dev.shayna.voiceportal.ui.PadTarget
import dev.shayna.voiceportal.ui.PadTouch
import dev.shayna.voiceportal.ui.pointerGain
import kotlin.math.abs

private fun <T> same(expected: T, actual: T) = check(expected == actual) { "expected $expected, got $actual" }
private fun near(expected: Float, actual: Float) = check(abs(expected - actual) < .01f) { "expected $expected, got $actual" }

private const val DENSITY = 2.5f
private const val UP = 4
private const val DOWN = 5
private const val LEFT = 6
private const val RIGHT = 7

/**
 * A trackpad with a clock. Distances are in dp. It has a button (1) from 0 to 60 dp across and down, a
 * button (2) right of that, and a strip from x = 330.
 */
private class Pad(mode: TapMode = TapMode.HOLD, natural: Boolean = true) {
    val gestures = PadGestures(DENSITY, 500).also { it.tapMode = mode; it.natural = natural }
    private val events = ArrayList<PadEvent>()
    private val fingers = LinkedHashMap<Int, Pair<Float, Float>>()
    private var now = 1_000L

    private fun touch(id: Int) = fingers.getValue(id).let { (x, y) -> PadTouch(id, x * DENSITY, y * DENSITY) }
    private fun target(x: Float, y: Float) = when {
        x >= 330 -> PadTarget.Strip
        y < 60 && x < 60 -> PadTarget.Button(1)
        y < 60 && x < 120 -> PadTarget.Button(2)
        else -> PadTarget.Surface
    }

    fun down(id: Int = 0, x: Float = 200f, y: Float = 200f) = apply {
        val first = fingers.isEmpty()
        fingers[id] = x to y
        events += gestures.down(touch(id), target(x, y), now, first)
    }

    /** Moves fingers by so much, evenly, in steps of about 8 ms. */
    fun move(dx: Float, dy: Float, ms: Int = 80, ids: List<Int> = fingers.keys.toList()) = apply {
        val steps = (ms / 8).coerceAtLeast(1)
        repeat(steps) {
            now += ms / steps
            for (id in ids) fingers[id] = fingers.getValue(id).let { (x, y) -> x + dx / steps to y + dy / steps }
            events += gestures.move(fingers.keys.map(::touch), now)
        }
    }

    /** Time passes, with a timer that rings when it was asked to. */
    fun rest(ms: Int) = apply {
        val until = now + ms
        while (true) {
            val at = gestures.deadline ?: break
            if (at > until) break
            now = maxOf(now, at)
            events += gestures.tick(now)
        }
        now = until
    }

    fun up(vararg ids: Int = fingers.keys.toIntArray()) = apply {
        for (id in ids) { events += gestures.up(touch(id), now); fingers.remove(id) }
    }

    fun cancel() = apply { events += gestures.cancel() }

    /** What was said since the last call, without the movement. */
    fun said(): List<PadEvent> = events.filter { it !is Move }.also { events.clear() }
    /** How far the pointer went since the last call, in dp. */
    fun moved(): Pair<Float, Float> = events.filterIsInstance<Move>()
        .let { all -> all.sumOf { it.dx.toDouble() }.toFloat() / DENSITY to all.sumOf { it.dy.toDouble() }.toFloat() / DENSITY }
        .also { events.clear() }
    fun quiet() = events.isEmpty()
}

private fun taps() {
    // At once, on the lift.
    val pad = Pad().down().rest(60)
    check(pad.quiet())
    same(listOf(Click(1)), pad.up().said())
    same(null, pad.gestures.deadline)
    // A thumb is not steady.
    same(listOf(Click(1)), Pad().down().move(3f, -4f, 40).up().said())
    // Two quick taps are two clicks.
    same(listOf(Click(1), Click(1)), Pad().down().rest(50).up().rest(60).down().rest(50).up().said())

    same(listOf(Click(3)), Pad().down(0).rest(20).down(1, 240f).rest(60).up(0).rest(15).up(1).said())
    same(listOf(Click(2)), Pad().down(0).down(1, 240f).rest(10).down(2, 280f).rest(60).up(2, 0, 1).said())
    // Rested too long, or slid: no tap. More fingers than three are a hand.
    same(emptyList(), Pad().down(0).rest(20).down(1, 240f).rest(500).up().said())
    same(emptyList(), Pad().down(0).down(1, 240f).move(0f, 12f, 40).up().said())
    same(emptyList(), Pad().down(0).down(1, 220f).down(2, 240f).down(3, 260f).rest(50).up().said())
    // One finger of a tap may lie on a button of the pad. That button is not meant.
    same(listOf(Press(1), Release(1), Click(3)), Pad().down(0, 50f, 50f).rest(20).down(1, 150f, 150f).rest(60).up().said())
}

private fun grab() {
    val pad = Pad().down().rest(319)
    check(pad.quiet())
    same(listOf(Down(1), Grabbed), pad.rest(1).said())
    pad.move(40f, 0f, 400)
    near(40f, pad.moved().first)
    // A second finger does not take it away, and is not a scroll.
    same(emptyList(), pad.down(1, 100f, 200f).move(0f, 60f, ids = listOf(1)).said())
    same(listOf(Up(1), Dropped), pad.up(0).said())
    // The rest of the hand cannot hold or click anything any more.
    same(emptyList(), pad.rest(1_000).up().said())

    // A finger that is under way does not grab when it stops.
    same(emptyList(), Pad().down().move(20f, 0f, 200).rest(1_000).up().said())
    // The timer is late: the finger lifted long before anybody looked.
    same(listOf(Down(1), Grabbed, Up(1), Dropped), Pad().down().rest(330).up().said())

    // Whatever ends the gesture, the button comes up exactly once.
    val held = Pad().down().rest(400)
    same(listOf(Down(1), Grabbed, Up(1), Dropped), held.cancel().said())
    same(emptyList(), held.cancel().move(50f, 0f).down(1).rest(900).up().said())
    same(listOf(Click(1)), held.down().rest(20).up().said())
    held.down().rest(400).said()
    held.gestures.linked = false
    same(listOf(Up(1), Dropped, NotLinked), held.move(20f, 0f).up().said())
}

private fun tapThenDrag() {
    fun pad() = Pad(TapMode.TAPDRAG)
    // The click waits, because the next touch could make it a drag.
    val tap = pad().down().rest(60).up().rest(179)
    check(tap.quiet())
    same(listOf(Click(1)), tap.rest(1).said())

    same(listOf(Down(1), Grabbed, Up(1), Dropped), pad().down().rest(50).up().rest(100).down().move(30f, 0f).up().said())
    same(listOf(Down(1), Grabbed), pad().down().rest(50).up().rest(100).down().rest(300).said())
    same(listOf(Click(1), Click(1)), pad().down().rest(50).up().rest(100).down().rest(50).up().said())
    // Without a tap before it, resting does nothing in this mode.
    same(emptyList(), pad().down().rest(2_000).up().rest(500).said())
    // The first tap is not forgotten when the second touch turns out to be something else.
    same(listOf(Click(1), Scroll(DOWN)), pad().down().rest(50).up().rest(50).down(0).down(1, 240f).move(0f, -30f).up().said())
    same(listOf(Click(1), Press(1), Release(1), Fire(1)), pad().down().rest(50).up().rest(50).down(0, 30f, 30f).rest(50).up().said())
    same(listOf(Click(1)), pad().down().rest(50).up().rest(50).down(0, 340f).up().rest(500).said())
    // An interrupted one is gone.
    same(emptyList(), pad().down().up().cancel().rest(500).said())
}

private fun pointer() {
    // Slowly, the pointer goes as far as the finger, from where it began to move.
    val slow = Pad().down().move(100f, 0f, 1_000).moved().first
    check(slow in 90f..93f) { "$slow" }
    val fast = Pad().down().move(100f, 0f, 60).moved().first
    check(fast > 1.8f * slow) { "$fast" }
    // It depends on the speed only, not on how far the finger already is from where it came down.
    val far = Pad().down().move(100f, 0f, 1_000).also { it.moved() }.move(100f, 0f, 1_000).moved().first
    near(100f, far)

    same(1f, pointerGain(0f)); same(1f, pointerGain(.25f)); near(2.6f, pointerGain(1.6f)); near(2.6f, pointerGain(9f))
    val gains = (0..200).map { pointerGain(it / 100f) }
    check(gains.zipWithNext().all { (a, b) -> b >= a && b - a < .03f }) { "$gains" }

    // A finger that takes over does not make the pointer jump.
    val turns = Pad().down(0).move(60f, 0f, 400).down(1, 100f, 300f).also { it.moved() }
    turns.up(0).move(5f, 0f)
    near(0f, turns.moved().first)
    turns.move(40f, 0f, 400)
    check(turns.moved().first in 30f..41f)
    same(emptyList(), turns.up().said())
}

private fun scrolling() {
    fun two(natural: Boolean = true) = Pad(natural = natural).down(0).rest(10).down(1, 240f)
    // The page follows the fingers: down shows what was above.
    same(List(3) { Scroll(UP) }, two().move(0f, 55f, 300).up().said())
    same(List(3) { Scroll(DOWN) }, two().move(0f, -55f, 300).up().said())
    same(List(2) { Scroll(LEFT) }, two().move(40f, 0f, 300).up().said())
    same(List(2) { Scroll(RIGHT) }, two().move(-40f, 0f, 300).up().said())
    same(List(3) { Scroll(DOWN) }, two(natural = false).move(0f, 55f, 300).up().said())
    same(List(2) { Scroll(RIGHT) }, two(natural = false).move(40f, 0f, 300).up().said())
    // Back again.
    same(listOf(Scroll(UP), Scroll(DOWN)), two().move(0f, 20f).move(0f, -20f).up().said())
    // 2:1 keeps it on one axis, and in between it goes both ways.
    same(List(5) { Scroll(DOWN) }, two().move(-42f, -92f, 400).up().said())
    same(setOf<PadEvent>(Scroll(DOWN), Scroll(RIGHT)), two().move(-60f, -60f, 400).up().said().toSet())
    // It began crooked, but it is clearly a way down.
    same(List(11) { Scroll(DOWN) }, two().move(-6f, -5f, 20).move(-24f, -195f, 400).up().said())

    // A flick of a few hundredths of a second, at different numbers of samples.
    for (ms in listOf(16, 40, 90)) same(listOf(Scroll(DOWN)), two().move(0f, -26f, ms).up().said())
    // Both fingers do not have to move.
    same(listOf(Scroll(UP)), two().move(0f, 40f, 200, listOf(1)).up().said())

    // The first finger is already moving the pointer when the second one lands. The pointer stops there.
    val early = Pad().down(0).move(16f, 0f, 40)
    check(early.moved().first > 0)
    early.down(1, 240f).move(0f, -40f, 200)
    same(0f to 0f, Pad().also { it.moved() }.moved())
    same(2, early.said().count { it == Scroll(DOWN) })
    early.move(0f, -40f, 200)
    near(0f, early.moved().second)
    // The same after a longer pause, because it did not get far.
    same(listOf(Scroll(DOWN)), Pad().down(0).move(15f, 0f, 300).down(1, 240f).move(0f, -26f).up().said())
    // Far, but the second finger came right after it.
    same(listOf(Scroll(DOWN)), Pad().down(0).move(40f, 0f, 100).down(1, 240f).move(0f, -26f).up().said())

    // Late and far: the first finger goes on with the pointer.
    val late = Pad().down(0).move(60f, 0f, 400).down(1, 240f)
    late.moved()
    late.move(0f, 60f, 600)
    near(60f, late.moved().second)
    same(emptyList(), late.up().said())

    // One finger lifts and comes back. No click, no grab, and the wheel turns again.
    same(listOf(Scroll(UP), Scroll(UP)), two().move(0f, 25f).up(1).rest(700).down(1, 240f, 240f).move(0f, 25f).up().said())
}

private fun strip() {
    same(List(3) { Scroll(UP) }, Pad().down(0, 340f).move(0f, 55f).up().said())
    same(List(3) { Scroll(DOWN) }, Pad().down(0, 340f).move(0f, -55f).up().said())
    same(List(3) { Scroll(UP) }, Pad(natural = false).down(0, 340f).move(0f, -55f).up().said())
    // It stays a strip when the thumb leaves it, and has only one direction.
    same(List(3) { Scroll(DOWN) }, Pad().down(0, 340f).move(-70f, -55f).up().said())
    // Tapping and resting on it do nothing.
    val pad = Pad().down(0, 340f)
    check(pad.gestures.onStrip)
    pad.rest(60).up()
    check(pad.quiet() && !pad.gestures.onStrip)
    check(Pad().down(0, 340f).move(0f, 9f).rest(2_000).up().quiet())
    // Another finger there does not disturb it.
    same(List(3) { Scroll(DOWN) }, Pad().down(0, 340f).down(1).move(0f, -55f).up().said())
}

private fun buttons() {
    val press = listOf(Press(1), Release(1))
    same(press + Fire(1), Pad().down(0, 30f, 30f).rest(100).up().said())
    same(press + Fire(1), Pad().down(0, 30f, 30f).move(8f, 8f).up().said())
    // Long, but not long enough to mean editing.
    same(press + Fire(1), Pad().down(0, 30f, 30f).rest(499).up().said())

    // Further than that it is the trackpad again, without a click.
    val slid = Pad().down(0, 30f, 30f).move(0f, 11f, 100)
    same(listOf(Press(1)), slid.said())
    slid.move(0f, 60f, 800)
    check(slid.moved().second in 57f..61f)
    same(emptyList(), slid.rest(2_000).up().said())
    same(press, Pad().down(0, 30f, 30f).move(0f, 40f).up().said())

    val held = Pad().down(0, 30f, 30f).rest(500)
    same(press + Hold(1), held.said())
    // Nothing until the finger is up: the button that is selected now must not move along.
    same(emptyList(), held.move(50f, 50f).down(1).up().said())
    same(listOf(Click(1)), held.down().up().said())

    // Two thumbs that overlap a little press two buttons.
    same(listOf(Press(1), Press(2), Release(1), Fire(1), Release(2), Fire(2)),
        Pad().down(0, 30f, 30f).rest(80).down(1, 90f, 30f).rest(40).up(0).rest(40).up(1).said())
    // One thumb points, the other presses.
    val both = Pad().down(0).move(60f, 0f, 400).down(1, 30f, 30f).rest(50)
    same(press + Fire(1), both.up(1).said())
    both.move(20f, 0f, 200)
    near(20f, both.moved().first)
    // Two fingers scroll wherever they land.
    same(listOf(Scroll(DOWN), Scroll(DOWN)), Pad().down(0, 30f, 50f).down(1, 90f, 50f).move(0f, -40f).up().said().filterIsInstance<Scroll>())
    // A late one could still have meant the button, so a little of the way is lost until it leaves that.
    same(listOf(Press(2), Release(2), Scroll(DOWN), Scroll(DOWN)), Pad().down(0).rest(200).down(1, 90f, 50f).move(0f, -50f).up().said())
    same(listOf(Scroll(DOWN), Scroll(DOWN)), Pad().down(0).down(1, 90f, 50f).move(0f, -40f).up().said())
}

private fun manyFingers() {
    fun three() = Pad().down(0).down(1, 240f).down(2, 280f)
    val drag = three().move(30f, 0f, 400)
    same(listOf(Down(1)), drag.said())
    drag.move(30f, 0f, 400)
    near(30f, drag.moved().first)
    same(listOf(Up(1)), drag.up().said())
    // The third finger comes when two have begun to scroll.
    same(listOf(Down(1), Up(1)), Pad().down(0).down(1, 240f).move(0f, 10f, 40).down(2, 280f).move(0f, 30f).up().said())

    fun four() = three().down(3, 180f)
    same(listOf(Pane(true)), four().move(-150f, 0f, 300).up().said())
    same(listOf(Pane(false)), four().move(80f, 10f, 200).up().said())
    same(emptyList(), four().move(-50f, 0f).up().said())
    same(emptyList(), four().move(-80f, 70f).up().said())
    // The fingers lift one after the other while they still move.
    same(listOf(Pane(true)), four().move(-80f, 0f, 100).up(3).move(-40f, 0f, 60).up(2).move(-40f, 0f, 60).up().said())
}

private fun withoutComputer() {
    val pad = Pad().also { it.gestures.linked = false }
    same(listOf(NotLinked), pad.down().move(40f, 0f).rest(600).up().said())
    same(listOf(NotLinked), pad.down(0, 340f).move(0f, 60f).up().said())
    // Buttons can be meant for the phone itself.
    same(listOf(Press(1), Release(1), Fire(1)), pad.down(0, 30f, 30f).rest(50).up().said())
    same(listOf(Press(1), Release(1), NotLinked), pad.down(0, 30f, 30f).move(40f, 40f).up().said())
}

fun main() {
    taps(); grab(); tapThenDrag(); pointer(); scrolling(); strip(); buttons(); manyFingers(); withoutComputer()
    println("trackpad gestures: ok")
}
