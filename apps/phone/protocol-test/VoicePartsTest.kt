import dev.shayna.voiceportal.BindingStep
import dev.shayna.voiceportal.KeyMode
import dev.shayna.voiceportal.Slot
import dev.shayna.voiceportal.ui.voiceRow
import dev.shayna.voiceportal.ui.voiceTileNote

private fun <T> same(expected: T, actual: T) = check(expected == actual) { "expected $expected, got $actual" }

private fun notes() {
    fun note(vararg steps: BindingStep) = voiceTileNote(Slot("Tile", steps.toList()))
    same("Super+Home", note(BindingStep.Key(49, 8)))
    same("Ctrl+Super+Menu", note(BindingStep.Key(64, 9)))
    same("holds F13", note(BindingStep.Key(97, 0, KeyMode.PRESS)))
    same("types “yes please”", note(BindingStep.Text("yes\nplease")))
    same("runs talk", note(BindingStep.Action("talk")))
    same("Mute or unmute the mic", note(BindingStep.Local.MUTE))
    same("Show or hide the phone keyboard", note(BindingStep.Keyboard))
    same("2 steps", note(BindingStep.Key(1), BindingStep.Key(2)))
    same("not bound yet", note())
}

private fun row() {
    // On a phone 360 dp wide, at 1 px per dp.
    val (dictate, hush) = voiceRow(340, 2, 6, 18, 0)
    same(0, dictate.left)
    same(340, hush.right)
    same(18, hush.left - dictate.right)
    // Both are rounded to whole pixels.
    check(dictate.width >= 2 * (hush.width - 1)) { "The first tile is ${dictate.width}, the other ${hush.width}" }

    for (tiles in 1..4) for (adds in listOf(0, 48)) {
        val cells = voiceRow(340, tiles, 6, 18, adds)
        same(tiles + if (adds > 0) 1 else 0, cells.size)
        same(340, cells.last().right)
        cells.zipWithNext().forEachIndexed { i, (a, b) -> same(if (i == 0) 18 else 6, b.left - a.right) }
        cells.forEach { check(it.width >= 48) { "$tiles tiles leave only ${it.width}" } }
    }
    same(emptyList(), voiceRow(340, 0, 6, 18, 0))
    same(listOf(0 to 48), voiceRow(340, 0, 6, 18, 48).map { it.left to it.right })
}

fun main() {
    notes()
    row()
    println("voice parts: ok")
}
