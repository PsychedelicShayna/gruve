import dev.shayna.voiceportal.BindingStep
import dev.shayna.voiceportal.KeyCatalog
import dev.shayna.voiceportal.KeyMode
import dev.shayna.voiceportal.KeyRepeat
import dev.shayna.voiceportal.ModifierLatch
import dev.shayna.voiceportal.ModifierLatch.State.ARMED
import dev.shayna.voiceportal.ModifierLatch.State.LOCKED
import dev.shayna.voiceportal.ModifierLatch.State.OFF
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

fun main() {
    latch(); repeat()
    println("Modifier latch and repeat rule passed")
}
