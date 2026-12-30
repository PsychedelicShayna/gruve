import dev.shayna.voiceportal.BindingStep
import dev.shayna.voiceportal.HeldButtons
import dev.shayna.voiceportal.InputPlan
import dev.shayna.voiceportal.KeyCatalog
import dev.shayna.voiceportal.KeyMode
import dev.shayna.voiceportal.KeyRepeat
import dev.shayna.voiceportal.ModifierLatch
import dev.shayna.voiceportal.ModifierLatch.State.ARMED
import dev.shayna.voiceportal.ModifierLatch.State.LOCKED
import dev.shayna.voiceportal.ModifierLatch.State.OFF
import dev.shayna.voiceportal.MotionBuffer
import dev.shayna.voiceportal.PhoneAction
import dev.shayna.voiceportal.PortalProtocol
import dev.shayna.voiceportal.Slot

private const val CTRL = 1
private const val ALT = 2
private const val SHIFT = 4
private const val SUPER = 8

private fun <T> same(expected: T, actual: T) = check(expected == actual) { "expected $expected, got $actual" }

private fun latch() {
    var time = 10_000L
    val latch = ModifierLatch { time }
    same(OFF, latch.state(CTRL))
    latch.tap(CTRL)
    same(ARMED, latch.state(CTRL))
    same(CTRL, latch.consume())
    same(OFF, latch.state(CTRL))

    // A second tap within 420 ms locks, a later one turns it off.
    latch.tap(CTRL); time += 420; latch.tap(CTRL)
    same(LOCKED, latch.state(CTRL))
    same(CTRL, latch.consume()); same(CTRL, latch.consume())
    time += 5_000; latch.tap(CTRL)
    same(OFF, latch.state(CTRL))
    time += 5_000; latch.tap(CTRL); time += 421; latch.tap(CTRL)
    same(OFF, latch.state(CTRL))

    // A quick tap after the key was sent arms again. It does not lock, because nothing was armed.
    time += 5_000; latch.tap(CTRL); latch.consume(); time += 100; latch.tap(CTRL)
    same(ARMED, latch.state(CTRL))
    latch.clear()

    // Each modifier has its own clock, and all of them go to one key.
    time += 5_000; latch.tap(CTRL); time += 100; latch.tap(ALT); time += 100; latch.tap(CTRL)
    same(LOCKED, latch.state(CTRL)); same(ARMED, latch.state(ALT))
    same(CTRL or ALT, latch.consume())
    same(LOCKED, latch.state(CTRL)); same(OFF, latch.state(ALT))
    latch.clear()
    same(0, latch.mask)

    // After a disconnect the first tap is a first tap, however soon it comes.
    latch.tap(SUPER); latch.clear(); latch.tap(SUPER)
    same(ARMED, latch.state(SUPER))
    latch.clear()

    // One key for two modifiers is on only while both are.
    time += 5_000; latch.tap(CTRL); time += 5_000; latch.tap(CTRL or SHIFT)
    same(ARMED, latch.state(CTRL or SHIFT)); same(CTRL or SHIFT, latch.mask)
    time += 100; latch.tap(CTRL or SHIFT)
    same(LOCKED, latch.state(CTRL or SHIFT))
    time += 100; latch.tap(CTRL or SHIFT)
    same(0, latch.mask)
    same(listOf(109, 111, 113, 115), ModifierLatch.keys(15))
}

private fun repeat() {
    fun key(id: Int, mods: Int = 0, mode: KeyMode = KeyMode.TAP) = Slot("", listOf(BindingStep.Key(id, mods, mode)))
    fun named(label: String) = KeyCatalog.keys.first { it.label == label }.id
    val yes = listOf("Left", "Right", "Up", "Down", "Backspace", "Delete", "Page Up", "Page Down", "Space", "Tab",
        "Volume Up", "Volume Down", "Brightness Up", "Brightness Down", "A", "Z", "0", "9", ";", ",", "*", "\\",
        "Numpad 8", "Numpad Left", "Numpad Page Down")
    val no = listOf("Enter", "Numpad Enter", "Escape", "Home", "End", "Insert", "Menu", "F1", "F12", "F13", "F24",
        "Left Ctrl", "Right Super", "Caps Lock", "Num Lock", "Print Screen", "Mute", "Media Play", "Next Track", "Power", "Mail")
    for (label in yes) check(KeyRepeat.repeats(key(named(label)))) { "$label should repeat" }
    for (label in no) check(!KeyRepeat.repeats(key(named(label)))) { "$label should not repeat" }
    val left = named("Left")
    check(KeyRepeat.repeats(key(left, CTRL or SHIFT)))
    check(KeyRepeat.repeats(key(left), CTRL))
    check(!KeyRepeat.repeats(key(left, SUPER)))
    check(!KeyRepeat.repeats(key(left), SUPER))
    check(!KeyRepeat.repeats(key(left, 0, KeyMode.PRESS)))
    val step = BindingStep.Key(left)
    for (steps in listOf(emptyList(), listOf(step, step), listOf(BindingStep.Text("a")), listOf(BindingStep.Action("a")),
        listOf(BindingStep.Preset("a")), listOf(BindingStep.Modifier(1)), listOf(BindingStep.Pointer(1)),
        listOf(BindingStep.Local.MUTE), listOf(BindingStep.Keyboard))) check(!KeyRepeat.repeats(Slot("", steps)))
}

private fun motion() {
    val buffer = MotionBuffer()
    val sent = mutableListOf<String>()
    fun drain(room: Int = Int.MAX_VALUE): Boolean {
        var left = room
        fun take(text: String): Boolean = (left-- > 0).also { if (it) sent += text }
        return buffer.drain({ x, y -> take("$x,$y") }, { take("w$it") })
    }
    // Fractions wait, one message holds 2048 at most, and nothing gets lost when there is no room.
    buffer.move(.6f, 0f); check(!drain()); same(emptyList<String>(), sent)
    buffer.move(.6f, 0f); check(!drain()); same(listOf("1,0"), sent); sent.clear()
    buffer.clear(); buffer.move(5000f, -3000f)
    check(drain(1)); same(listOf("2048,-2048"), sent)
    check(!drain()); same(listOf("2048,-2048", "2048,-952", "904,0"), sent); sent.clear()
    buffer.move(Float.NaN, 1f); buffer.move(1f, Float.POSITIVE_INFINITY); check(!buffer.waiting)

    // Motion goes first, opposite steps cancel, and a long flick is capped.
    repeat(3) { buffer.scroll(5) }; buffer.scroll(4); buffer.scroll(7); buffer.scroll(6); buffer.move(2f, 0f)
    check(!drain()); same(listOf("2,0", "w5", "w5"), sent); sent.clear()
    repeat(500) { buffer.scroll(5) }; drain(); same(MotionBuffer.WHEEL_CAP, sent.size)
    buffer.scroll(4); buffer.move(9f, 9f); buffer.clear(); check(!buffer.waiting); same(null, buffer.takeMove())
    buffer.move(3f, -3f); same(3 to -3, buffer.takeMove()); check(!buffer.waiting)
}

/** Commands as text: k=key tap, +k=press, -k=release with key/modifiers, b=button/action, t=text, a=action. */
private fun wire(plan: InputPlan) = plan.commands.map { command ->
    val data = command.data
    when (command.op) {
        PortalProtocol.KEY -> listOf("k", "+k", "-k")[data[3].toInt()] + (((data[0].toInt() and 255) shl 8) or (data[1].toInt() and 255)) +
            (if (data[2].toInt() != 0) "/${data[2]}" else "")
        PortalProtocol.BUTTON -> "b${data[0]}/${data[1]}"
        PortalProtocol.TEXT -> "t" + String(data)
        PortalProtocol.ACTION -> "a" + String(data)
        else -> error("op ${command.op}")
    }
}

private fun plans() {
    var time = 0L
    val latch = ModifierLatch { time }
    val held = HeldButtons()
    /** Works out one press and takes it over, as after a successful send. */
    fun press(work: InputPlan.() -> Unit): List<String> {
        time += 1_000
        val plan = InputPlan(latch, held).apply(work)
        latch.take(plan.latch); held.take(plan.held)
        return wire(plan)
    }
    fun arm(bits: Int) = press { addAll(listOf(BindingStep.Modifier(bits))) }
    fun lock(bits: Int) { latch.tap(bits); latch.tap(bits); same(LOCKED, latch.state(bits)) }

    // A key uses up what is armed and gets it once.
    same(emptyList<String>(), arm(CTRL))
    same(listOf("k3/1", "k22"), press { addAll(listOf(BindingStep.Key(3), BindingStep.Key(22))) })
    same(0, latch.mask)

    // A typed letter becomes a chord, whole words do not, and locked modifiers stay.
    arm(CTRL); same(listOf("k3/1"), press { typed("c") }); same(listOf("k3"), press { typed("c") })
    arm(SHIFT); same(listOf("k1/4"), press { typed("a") })
    arm(CTRL); same(listOf("k8", "k9"), press { typed("hi") }); same(0, latch.mask)
    same(listOf("tcafé"), press { typed("café") })
    same(emptyList<String>(), press { typed("") })
    lock(ALT); same(listOf("k1/2"), press { typed("a") }); same(listOf("k2/6"), press { typed("B") })
    same(LOCKED, latch.state(ALT))
    latch.clear()

    // Ctrl+click: press the modifier, click, release it.
    same(listOf("b1/2"), press { pointer(1, InputPlan.CLICK) })
    arm(CTRL); same(listOf("+k109", "b1/2", "-k109"), press { pointer(1, InputPlan.CLICK) }); same(0, latch.mask)
    lock(CTRL or SHIFT)
    repeat(2) { same(listOf("+k109", "+k113", "b3/2", "-k113", "-k109"), press { addAll(listOf(BindingStep.Pointer(3))) }) }
    latch.clear()

    // Super+drag holds Super until the button is up, and a second button does not take it away.
    arm(SUPER); same(listOf("+k115", "b1/1"), press { pointer(1, InputPlan.DOWN) }); check(1 in held)
    same(0, latch.mask)
    same(emptyList<String>(), press { pointer(1, InputPlan.CLICK) }) // the computer would end the session
    arm(SUPER or CTRL); same(listOf("+k109", "b3/2", "-k109"), press { pointer(3, InputPlan.CLICK) })
    same(listOf(1), held.buttons)
    same(listOf("b1/0", "-k115"), press { pointer(1, InputPlan.RELEASE) }); same(emptyList<Int>(), held.buttons)
    // A release is sent even if nothing is known to be down.
    same(listOf("b2/0"), press { pointer(2, InputPlan.RELEASE) })

    // A modifier inside a macro switches and never locks. Text and host actions use up what is armed.
    same(listOf("k3/1"), press { addAll(listOf(BindingStep.Modifier(CTRL), BindingStep.Key(3))) })
    press { addAll(listOf(BindingStep.Key(3), BindingStep.Modifier(CTRL))) }; same(ARMED, latch.state(CTRL))
    same(listOf("tx"), press { addAll(listOf(BindingStep.Text("x"))) }); same(0, latch.mask)
    arm(ALT); same(listOf("astt"), press { addAll(listOf(BindingStep.Action("stt"))) }); same(0, latch.mask)

    // Phone actions leave the modifiers alone and send nothing.
    arm(CTRL)
    val local = InputPlan(latch, held).apply { addAll(listOf(BindingStep.Local.PANEL, BindingStep.Local.MENU, BindingStep.Keyboard, BindingStep.Local.VOICE)) }
    same(listOf(PhoneAction.TOGGLE_DECK, PhoneAction.OPEN_MORE, PhoneAction.TOGGLE_KEYBOARD, PhoneAction.OPEN_VOICE), local.actions.toList())
    check(local.commands.isEmpty()); same(CTRL, local.latch.mask)

    // A plan that fails or is not sent changes nothing.
    for (bad in listOf(BindingStep.Preset("gone"), BindingStep.Unknown("{}"), BindingStep.Action("bad name"), BindingStep.Text("\u0000"))) {
        val failed = runCatching { InputPlan(latch, held).addAll(listOf(BindingStep.Key(1), bad)) }
        check(failed.isFailure) { "$bad was accepted" }
        same(CTRL, latch.mask)
    }
}

fun main() {
    latch(); repeat(); motion(); plans()
    println("Modifier latch, repeat rule, motion backlog and what a press sends passed")
}
