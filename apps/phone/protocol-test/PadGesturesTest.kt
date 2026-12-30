import dev.shayna.voiceportal.TapMode
import dev.shayna.voiceportal.ui.PadBox
import dev.shayna.voiceportal.ui.PadEdit
import dev.shayna.voiceportal.ui.PadEditor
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
import dev.shayna.voiceportal.ui.PadGrid
import dev.shayna.voiceportal.ui.PadTarget
import dev.shayna.voiceportal.ui.PadTouch
import dev.shayna.voiceportal.ui.pointerGain
import kotlin.math.abs
import kotlin.random.Random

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

/** Hands do anything. Whatever that is, all that goes down comes up again, and only once. */
private fun nothingStaysHeld() {
    val random = Random(7)
    repeat(20_000) {
        val pad = Pad(TapMode.entries.random(random))
        val down = LinkedHashSet<Int>()
        repeat(random.nextInt(2, 14)) {
            when (random.nextInt(12)) {
                in 0..3 -> (0..4).firstOrNull { it !in down }?.let { down += it; pad.down(it, random.nextInt(360).toFloat(), random.nextInt(200).toFloat()) }
                in 4..6 -> if (down.isNotEmpty()) pad.move(random.nextInt(-80, 80).toFloat(), random.nextInt(-80, 80).toFloat(), random.nextInt(8, 200), down.filter { random.nextBoolean() })
                in 7..8 -> down.randomOrNull(random)?.let { down -= it; pad.up(it) }
                9 -> pad.gestures.linked = random.nextInt(4) > 0
                10 -> pad.rest(random.nextInt(600))
                11 -> if (random.nextInt(4) == 0) pad.cancel()
            }
        }
        val all = pad.up().rest(1_000).said()
        val holding = ArrayList<PadEvent>()
        for (event in all) when (event) {
            is Down -> { check(holding.none { it is Down }) { "$all" }; holding += event }
            is Up -> check(holding.remove(Down(event.button))) { "$all" }
            // The computer ends the session when a button that is held is clicked.
            is Click -> check(holding.none { it is Down }) { "$all" }
            is Press -> holding += event
            is Release -> check(holding.remove(Press(event.id))) { "$all" }
            else -> Unit
        }
        check(holding.isEmpty() && pad.gestures.deadline == null && !pad.gestures.onStrip) { "$all" }
    }
}

// ------------------------------------------------------------------ edit mode

private const val WIDTH = 400
private const val HEIGHT = 800

/** The layout as the real edit session would keep it. Pixels, with a density of 1. */
private class Edit(vararg boxes: PadBox) {
    var boxes = boxes.toList()
    var selected: Long? = null
    val editor = PadEditor(1f, 500)
    val said = ArrayList<PadEdit>()
    private var now = 0L
    private var x = 0f
    private var y = 0f

    private fun take(events: List<PadEdit>) = events.forEach { event ->
        said += event
        when (event) {
            is PadEdit.Select -> selected = event.id
            is PadEdit.Place -> boxes = boxes.map { if (it.id == event.box.id) event.box else it }
            is PadEdit.Create -> { boxes += event.box.copy(id = 99); selected = 99 }
            PadEdit.Void -> selected = null
            is PadEdit.Bind -> Unit
        }
    }

    fun down(x: Float, y: Float) = apply { this.x = x; this.y = y; take(editor.down(PadTouch(0, x, y), now, boxes, selected, WIDTH, HEIGHT)) }
    fun move(dx: Float, dy: Float) = apply { x += dx; y += dy; now += 16; take(editor.move(PadTouch(0, x, y), now)) }
    fun rest(ms: Int) = apply { now += ms; take(editor.tick(now)) }
    fun up() = apply { take(editor.up(PadTouch(0, x, y), now)) }
    fun tap(x: Float, y: Float) = down(x, y).rest(60).up()
    fun box(id: Long) = boxes.first { it.id == id }
}

private fun selecting() {
    val low = PadBox(1, .25f, .25f, .25f, .25f)
    val edit = Edit(low, PadBox(2, .25f, .25f, .25f, .25f), PadBox(3, .375f, .25f, .25f, .25f), PadBox(4, .75f, .75f, .125f, .125f))
    // All three lie here. Taps go from the front to the back, and then start again.
    same(listOf<Long?>(3, 2, 1, 3), List(4) { edit.tap(175f, 250f).selected })
    // Only two lie here, and the selected one is not one of them.
    same(listOf<Long?>(2, 1, 2), List(3) { edit.tap(120f, 250f).selected })
    // A button alone stays selected.
    same(listOf<Long?>(4, 4), List(2) { edit.tap(320f, 640f).selected })
    check(edit.said.none { it is PadEdit.Place })

    // The covered one can be dragged from under the others.
    edit.selected = 1
    edit.down(175f, 250f).move(0f, 200f).up()
    same(1L, edit.selected)
    same(low.copy(y = .5f), edit.box(1))
}

private fun moving() {
    val edit = Edit(PadBox(1, .025f, .055f, .19f, .15f), PadBox(2, .5f, .5f, .25f, .125f))
    // At once, and selected by the same touch. Nothing changes before the lift.
    edit.down(250f, 440f).move(13f, 0f)
    same(2L, edit.selected)
    same(.5f + 1 / 32f, edit.editor.moving!!.x)
    same(.5f, edit.box(2).x)
    edit.move(40f, 50f).up()
    same(null, edit.editor.moving)
    same(PadBox(2, .625f, .5625f, .25f, .125f), edit.box(2))
    same(listOf(PadEdit.Select(2), PadEdit.Place(edit.box(2))), edit.said.toList())
    // Every place it can get is on the grid, or at the far edge.
    for (dx in -300..300 step 7) {
        val x = Edit(PadBox(1, .025f, .055f, .19f, .15f)).down(20f, 60f).move(dx.toFloat(), 30f).up().box(1).x
        check(x * 32 == (x * 32).toInt().toFloat() || x == 1 - .19f) { "$x" }
        check(x in 0f..(1 - .19f))
    }
    // An unsteady tap is no move, and coming back to the start is none either.
    edit.said.clear()
    edit.down(260f, 460f).move(5f, 5f).up().down(260f, 460f).move(60f, 0f).move(-60f, 0f).up()
    same(emptyList<PadEdit>(), edit.said.toList())
    // Interrupted: everything stays.
    edit.down(260f, 460f).move(60f, 0f)
    edit.editor.cancel()
    edit.up()
    same(emptyList<PadEdit>(), edit.said.toList())
    // Another finger does not count.
    edit.down(260f, 460f)
    same(emptyList(), edit.editor.move(PadTouch(1, 0f, 0f), 10) + edit.editor.up(PadTouch(1, 0f, 0f), 10))
    same(null, edit.editor.moving)
}

private fun resizing() {
    val edit = Edit(PadBox(1, .25f, .25f, .25f, .25f), PadBox(2, .025f, .5f, .19f, .125f)).apply { selected = 1 }
    val (x, y) = PadEditor.handle(200f, 400f, WIDTH, HEIGHT, 1f)
    // The handle reaches out of the button, so that it is not under the finger that looks for it.
    edit.down(x + 12, y + 12).move(50f, 50f).up()
    same(PadBox(1, .25f, .25f, .375f, .3125f), edit.box(1))
    same(1, edit.said.size)
    // 44 dp are .11 of the width, and the next line behind that is 4 of 32.
    edit.down(248f, 448f).move(-400f, -400f).up()
    same(PadBox(1, .25f, .25f, .125f, .0625f), edit.box(1))
    check(edit.box(1).width * WIDTH >= 44 && edit.box(1).height * HEIGHT >= 44)
    // The far edges are the end.
    edit.down(148f, 248f).move(900f, 900f).up()
    same(1f to 1f, edit.box(1).let { it.right to it.bottom })
    // The edge snaps, also when the button does not begin on a line.
    edit.selected = 2
    edit.down(84f, 498f).move(26f, 0f).up()
    near(.28125f, edit.box(2).right)
    same(.125f, edit.box(2).height)
    // Without a selection the corner is a part of the button like any other.
    edit.selected = null
    edit.down(110f, 495f).move(0f, 100f).up()
    same(.625f, edit.box(2).y)
    // At the edges of the trackpad the handle can still be seen and hit.
    same(389f to 789f, PadEditor.handle(400f, 800f, WIDTH, HEIGHT, 1f))

    // On a trackpad that is too low for 44 dp the button is not made larger behind the user's back.
    val low = PadEditor(1f, 500)
    low.down(PadTouch(0, 198f, 48f), 0, listOf(PadBox(1, .25f, .25f, .25f, .25f)), 1, WIDTH, 100)
    low.move(PadTouch(0, 250f, 48f), 10)
    same(PadBox(1, .25f, .25f, .375f, .25f), low.moving)
}

private fun holding() {
    val edit = Edit(PadBox(1, .25f, .25f, .25f, .25f))
    edit.down(150f, 250f).rest(499)
    same(listOf<PadEdit>(PadEdit.Select(1)), edit.said.toList())
    edit.rest(1)
    same(PadEdit.Bind(1), edit.said.last())
    // The finger is still there. It must not drag what it just opened.
    edit.move(100f, 100f).up()
    same(2, edit.said.size)
    // Dragging and stopping is not holding.
    edit.down(150f, 250f).move(40f, 0f).rest(2_000).up()
    check(edit.said.last() is PadEdit.Place)

    // A new button has its middle under the finger, on the grid.
    edit.said.clear()
    edit.down(300f, 600f).rest(500).up()
    val new = edit.box(99)
    same(listOf<PadEdit>(PadEdit.Create(new.copy(id = 0))), edit.said.toList())
    check(abs((new.x + new.right) / 2 * WIDTH - 300) <= WIDTH / 64f && abs((new.y + new.bottom) / 2 * HEIGHT - 600) <= HEIGHT / 64f) { "$new" }
    same(new.x, PadGrid.snap(new.x)); same(new.y, PadGrid.snap(new.y))
    check(new.width * WIDTH >= 44 && new.height * HEIGHT >= 44)
    // In a corner it is moved in, and on a low trackpad it is high enough to be hit.
    Edit().down(399f, 799f).rest(500).box(99).let { same(1f to 1f, it.right to it.bottom) }
    val low = PadEditor(1f, 500)
    low.down(PadTouch(0, 200f, 100f), 0, emptyList(), null, WIDTH, 200)
    check((low.tick(500).single() as PadEdit.Create).box.let { it.height * 200 >= 44 && it.bottom <= 1 })

    // Emptiness: first it deselects, then there is nothing left to do but leave.
    same(listOf<PadEdit>(PadEdit.Void), edit.apply { said.clear() }.tap(20f, 780f).said.toList())
    same(null, edit.selected)
    same(emptyList<PadEdit>(), edit.apply { said.clear() }.down(20f, 780f).move(60f, 0f).up().said.toList())
}

fun main() {
    taps(); grab(); tapThenDrag(); pointer(); scrolling(); strip(); buttons(); manyFingers(); withoutComputer(); nothingStaysHeld()
    selecting(); moving(); resizing(); holding()
    println("trackpad gestures and arranging buttons: ok")
}
