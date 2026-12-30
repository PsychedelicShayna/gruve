import dev.shayna.voiceportal.Detent.CLOSED
import dev.shayna.voiceportal.Detent.OPEN
import dev.shayna.voiceportal.Detent.PEEK
import dev.shayna.voiceportal.FaceId
import dev.shayna.voiceportal.FaceId.KEYS
import dev.shayna.voiceportal.FaceId.MIC
import dev.shayna.voiceportal.FaceId.MORE
import dev.shayna.voiceportal.FaceId.VOICE
import dev.shayna.voiceportal.ui.Arrangement
import dev.shayna.voiceportal.ui.Box
import dev.shayna.voiceportal.ui.Parts
import dev.shayna.voiceportal.ui.ScreenState
import dev.shayna.voiceportal.ui.fitLabel
import dev.shayna.voiceportal.ui.tapped

private fun <T> same(expected: T, actual: T) = check(expected == actual) { "expected $expected, got $actual" }

private fun deck() {
    val start = ScreenState()
    same(KEYS to PEEK, start.face to start.detent)

    // The active tab folds the deck and brings back the height it had.
    same(CLOSED, start.tapTab(KEYS).detent)
    same(PEEK, start.tapTab(KEYS).tapTab(KEYS).detent)
    same(OPEN, start.settle(OPEN).tapTab(KEYS).tapTab(KEYS).detent)
    // Another tab keeps the height, but never shows nothing.
    same(VOICE to OPEN, start.settle(OPEN).tapTab(VOICE).let { it.face to it.detent })
    same(MIC to PEEK, start.settle(CLOSED).tapTab(MIC).let { it.face to it.detent })
    // Started folded: the first tap has to show something.
    same(PEEK, ScreenState(detent = CLOSED).tapTab(KEYS).detent)

    same(listOf(PEEK, OPEN, PEEK), generateSequence(CLOSED) { it.tapped() }.drop(1).take(3).toList())

    same(MIC to OPEN, start.show(MIC, OPEN).let { it.face to it.detent })
    same(MORE to PEEK, start.settle(CLOSED).show(MORE, null).let { it.face to it.detent })
    same(MORE to CLOSED, start.show(MORE, CLOSED).let { it.face to it.detent })
}

private fun typingAndEditing() {
    // The phone keyboard and the height of the deck do not know each other.
    val open = ScreenState(face = VOICE, detent = OPEN)
    same(open, open.type(true).type(false))
    same(OPEN, open.type(true).detent)
    // A face cannot be seen behind the keyboard.
    same(false, open.type(true).show(MIC, OPEN).typing)

    val editing = ScreenState(face = MORE, detent = CLOSED).type(true).edit(true)
    same(listOf(KEYS, PEEK, true, false), listOf(editing.face, editing.detent, editing.editing, editing.typing))
    same(VOICE to OPEN, open.edit(true).let { it.face to it.detent })
    same(editing, editing.type(true))
}

private fun back() {
    val typing = ScreenState(detent = OPEN).type(true)
    val folded = typing.back(true)!!
    same(false to OPEN, folded.typing to folded.detent)
    same(PEEK, folded.back(true)!!.detent)
    same(null, folded.back(true)!!.back(true))
    same(null, ScreenState(detent = CLOSED).back(true))
    same(null, ScreenState(detent = OPEN).back(false))
    val editing = ScreenState(detent = OPEN).edit(true)
    same(false to OPEN, editing.back(true)!!.let { it.editing to it.detent })
}

private fun arrangement() {
    val parts = Parts(status = 28, bar = 56, column = 300, smallestPad = 90)
    val edges = Box(0, 24, 0, 16)
    val portrait = Arrangement.of(360, 760, edges, parts, false, 92)
    same(Box(0, 24, 360, 52), portrait.status)
    same(Box(0, 52, 360, 596), portrait.pad)
    same(Box(0, 596, 360, 688), portrait.deck)
    same(Box(0, 688, 360, 744), portrait.bar)

    // A large deck above a large phone keyboard leaves some trackpad, and nothing overlaps.
    val keyboard = Arrangement.of(360, 640, Box(0, 24, 0, 330), parts.copy(bar = 0), false, 400)
    same(90, keyboard.pad.height)
    same(keyboard.pad.bottom, keyboard.deck.top)
    same(310, keyboard.deck.bottom)
    same(0, keyboard.bar.height)
    same(Arrangement.deckLimit(640, Box(0, 24, 0, 330), parts.copy(bar = 0), false), keyboard.deck.height)

    val landscape = Arrangement.of(760, 360, Box(30, 0, 40, 0), parts, true, 10)
    same(Box(30, 0, 420, 360), landscape.pad)
    same(Box(420, 0, 720, 28), landscape.status)
    same(Box(420, 28, 720, 304), landscape.deck)
    same(Box(420, 304, 720, 360), landscape.bar)

    // Windows too small for anything still give boxes that are not inside out.
    for (wide in listOf(true, false)) for (size in listOf(0, 40, 100)) {
        val tiny = Arrangement.of(size, size, Box(0, 24, 0, 16), parts, wide, 300)
        for (box in listOf(tiny.status, tiny.pad, tiny.deck, tiny.bar)) check(box.width >= 0 && box.height >= 0) { "$tiny" }
    }
}

private fun labels() {
    fun fit(label: String, width: Float) = fitLabel(label, width, 10f, 6f) { it.length * 10f }
    same(listOf("Ctrl") to 10f, fit("Ctrl", 40f).let { it.lines to it.size })
    same(listOf("Ctrl") to 9f, fit("Ctrl", 36f).let { it.lines to it.size })
    // Smaller than that, a break at a space is better than small letters.
    same(listOf("Right", "click") to 8.2f, fit("Right click", 60f).let { it.lines to it.size })
    same(listOf("a long", "label") to 7.5f, fit("a long label", 45f).let { it.lines to it.size })
    // Without a space it shrinks, and at the end it is cut.
    same(listOf("Backspace") to 6f, fit("Backspace", 54f).let { it.lines to it.size })
    same(listOf("Back…") to 6f, fit("Backspace", 30f).let { it.lines to it.size })
    same(listOf("…"), fit("Backspace", 0f).lines)
    same(listOf(""), fit("", 0f).lines)
}

fun main() {
    deck(); typingAndEditing(); back(); arrangement(); labels()
    println("screen states, arrangement and labels: ok")
}
