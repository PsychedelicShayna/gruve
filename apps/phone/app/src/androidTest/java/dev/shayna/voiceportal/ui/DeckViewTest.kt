package dev.shayna.voiceportal.ui

import android.content.Context
import android.content.SharedPreferences
import android.test.AndroidTestCase
import android.view.MotionEvent
import android.view.View
import android.view.View.MeasureSpec
import android.view.ViewGroup
import dev.shayna.voiceportal.Detent
import dev.shayna.voiceportal.FaceId
import dev.shayna.voiceportal.Slot
import java.lang.reflect.Proxy

/**
 * The deck with the real Keys face and a finger, measured and laid out by hand. It is not in a window,
 * so nothing moves by itself: the deck is at once where it would come to rest, and holding does nothing.
 */
class DeckViewTest : AndroidTestCase() {
    private lateinit var prefs: SharedPreferences
    private lateinit var host: TestHost
    private lateinit var deck: DeckView
    private val density get() = context.resources.displayMetrics.density

    override fun setUp() {
        super.setUp()
        prefs = context.getSharedPreferences("deck-view-test", 0)
        prefs.edit().clear().commit()
        host = TestHost(context, prefs)
        val keys = KeysFace(host)
        val other = object : Face {
            override val id = FaceId.VOICE
            override val title = "Other"
            override val primary = KeyGrid(context, 2, Theme.TILE_HEIGHT).apply { addView(KeyButton(context, Shape.TILE)) }
            override val more = KeyGrid(context, 1, Theme.TILE_HEIGHT).apply { repeat(20) { addView(KeyButton(context, Shape.TILE)) } }
            override fun refresh() {}
        }
        deck = DeckView(host, mapOf(FaceId.KEYS to keys, FaceId.VOICE to other))
        host.onChange = { keys.refresh(); deck.refresh(); place() }
        host.edit.addListener(host.onChange)
        host.onChange()
    }

    override fun tearDown() {
        prefs.edit().clear().commit()
        super.tearDown()
    }

    /** At the bottom of a space of 360 × 600 dp, as in the shell. */
    private fun place() {
        val mode = if (host.landscape) MeasureSpec.EXACTLY else MeasureSpec.AT_MOST
        deck.measure(MeasureSpec.makeMeasureSpec(px(360), MeasureSpec.EXACTLY), MeasureSpec.makeMeasureSpec(px(600), mode))
        deck.layout(0, px(600) - deck.measuredHeight, px(360), px(600))
    }

    private fun px(dp: Int) = (dp * density + .5f).toInt()
    /** Every row is rounded to whole pixels, so on a screen with an odd density a stack of them is a little off. */
    private fun assertDp(expected: Int, pixels: Int) = assertEquals(expected.toFloat(), pixels / density, 3f)
    private fun keys() = descendants(deck).filterIsInstance<SlotKey>().filter(::shows)
    /** View.isShown is always false outside a window. */
    private fun shows(view: View): Boolean = view.visibility == View.VISIBLE && (view === deck || shows(view.parent as View))
    private fun key(label: String) = keys().first { it.label == label }
    private fun descendants(view: View): List<View> =
        listOf(view) + if (view is ViewGroup) (0 until view.childCount).flatMap { descendants(view.getChildAt(it)) } else emptyList()

    /** The middle of a view, in the space that the deck lies in. */
    private fun middle(view: View): Pair<Float, Float> {
        var x = view.width / 2f; var y = view.height / 2f
        var at: Any? = view
        while (at is View) { x += at.x; y += at.y - ((at.parent as? View)?.scrollY ?: 0); at = at.parent }
        return x to y
    }

    private var time = 1_000L
    private var downAt = 0L
    private fun touch(action: Int, x: Float, y: Float) {
        if (action == MotionEvent.ACTION_DOWN) downAt = time
        val event = MotionEvent.obtain(downAt, time, action, x, y, 0)
        // The raw position stays that of the space, as it does for a view in a window.
        event.offsetLocation(-deck.left.toFloat(), -deck.top.toFloat())
        deck.dispatchTouchEvent(event)
        event.recycle()
        time += 16
        place()
    }

    private fun drag(from: Pair<Float, Float>, to: Pair<Float, Float>, steps: Int, lift: Boolean = true) {
        touch(MotionEvent.ACTION_DOWN, from.first, from.second)
        for (i in 1..steps) touch(MotionEvent.ACTION_MOVE, from.first + (to.first - from.first) * i / steps, from.second + (to.second - from.second) * i / steps)
        if (lift) touch(MotionEvent.ACTION_UP, to.first, to.second)
    }

    private fun grabber() = px(180).toFloat() to deck.top + 20 * density

    fun testHeights() {
        assertDp(36 + 56, deck.height)
        host.setDetent(Detent.OPEN)
        assertDp(36 + 56 + 3 * 56, deck.height)
        host.setDetent(Detent.CLOSED)
        assertDp(36, deck.height)
        assertTrue(keys().isEmpty())
        // Another face stops at its limit and scrolls.
        host.face = FaceId.VOICE
        host.setDetent(Detent.OPEN)
        assertDp(36 + 300 + 6 + 6 + 62 + 6, deck.height)
    }

    fun testTheDeckFollowsTheFingerAndSnaps() {
        val (x, y) = grabber()
        drag(x to y, x to y - 100 * density, 60, lift = false)
        val pulled = deck.height
        assertTrue("$pulled", pulled / density in 36f + 56 + 85..36f + 56 + 101)
        // The bottom row has not moved.
        assertDp(600 - 6 - 25, middle(key("Ctrl")).second.toInt())
        touch(MotionEvent.ACTION_UP, x, y - 100 * density)
        assertEquals(Detent.OPEN, host.detent)
        assertDp(36 + 56 + 3 * 56, deck.height)

        val (x2, y2) = grabber()
        drag(x2 to y2, x2 to y2 + 220 * density, 120)
        assertEquals(Detent.CLOSED, host.detent)
    }

    fun testAFlickGoesOneStep() {
        val (x, y) = grabber()
        drag(x to y, x to y + 30 * density, 2)
        assertEquals(Detent.CLOSED, host.detent)
        val (x2, y2) = grabber()
        drag(x2 to y2, x2 to y2 - 30 * density, 2)
        assertEquals(Detent.PEEK, host.detent)
    }

    fun testATapStepsAndASwipeTurnsThePage() {
        for (expected in listOf(Detent.OPEN, Detent.PEEK)) {
            grabber().let { drag(it, it, 0) }
            assertEquals(expected, host.detent)
        }
        host.setDetent(Detent.OPEN)
        val (x, y) = grabber()
        drag(x to y, x - 90 * density to y, 20)
        assertEquals(1, host.ui.page)
        key("New win")
        drag(x to y, x + 90 * density to y, 20)
        drag(x to y, x + 90 * density to y, 20)
        assertEquals(host.edit.deck.pages.lastIndex, host.ui.page)
    }

    fun testKeysActOnTouchDown() {
        host.setDetent(Detent.OPEN)
        val (x, y) = middle(key("←"))
        touch(MotionEvent.ACTION_DOWN, x, y)
        assertEquals(listOf("press ←"), host.log)
        touch(MotionEvent.ACTION_UP, x, y)
        assertEquals(listOf("press ←", "release ←"), host.log)
        // In the gap above it, nearer to it than to the key above.
        host.log.clear()
        touch(MotionEvent.ACTION_DOWN, x, y - 27 * density)
        assertEquals(listOf("press ←"), host.log)
        touch(MotionEvent.ACTION_CANCEL, x, y)
        assertEquals("release ←", host.log.last())
    }

    /** As a screen reader does it, because the timer of a finger needs a window. */
    fun testHoldingOpensEditModeUnlessTheKeyRepeats() {
        host.setDetent(Detent.OPEN)
        assertFalse(key("←").performLongClick())
        assertFalse(host.editing)
        assertTrue(key("Esc").performLongClick())
        assertTrue(host.editing)
        assertEquals(Selection.Key(0, 0), host.edit.selection)
    }

    fun testDraggedKeysTradePlaces() {
        host.setDetent(Detent.OPEN)
        host.startEditing(null)
        val before = host.edit.deck
        drag(middle(key("Esc")), middle(key("End")), 10)
        assertEquals("End", host.edit.deck.pages[0].slots[0]?.label)
        assertEquals("Esc", host.edit.deck.pages[0].slots[7]?.label)
        assertEquals(Selection.Key(0, 7), host.edit.selection)
        assertTrue(host.log.isEmpty())
        host.edit.undo()
        assertEquals(before, host.edit.deck)
        assertFalse(host.edit.canUndo)
    }

    fun testTypingShowsTheEditorAndTheModifiers() {
        host.face = FaceId.VOICE
        host.setDetent(Detent.OPEN)
        host.typing = true
        deck.refresh()
        // MainActivity opens the phone keyboard right after this, before any layout.
        assertTrue(shows(deck.editor))
        host.onChange()
        assertEquals(listOf("Ctrl", "Alt", "Shift", "Super"), keys().map { it.label })
        host.typing = false
        host.onChange()
        assertFalse(shows(deck.editor))
        assertTrue(keys().isEmpty())
        assertDp(36 + 300 + 6 + 6 + 62 + 6, deck.height)
    }

    fun testLandscapeFillsItsHeight() {
        host.landscape = true
        host.onChange()
        assertDp(600, deck.height)
        val (x, y) = grabber()
        drag(x to y, x to y + 200 * density, 20)
        assertDp(600, deck.height)
        assertDp(600 - 6 - 25, middle(key("Super")).second.toInt())
        assertDp(600 - 6 - 50 - 6 - 25, middle(key("→")).second.toInt())
    }

    private class TestHost(override val context: Context, override val prefs: SharedPreferences) : Host by nothing() {
        private val engine = Engine(context, prefs)
        override val ui = engine.ui
        override val remote = engine.remote
        override val edit = engine.edit
        override val computers = engine.computers
        override var face = FaceId.KEYS
        private var height = Detent.PEEK
        override val detent get() = if (landscape) Detent.OPEN else height
        override var typing = false
        override val editing get() = edit.active
        override var landscape = false
        val log = ArrayList<String>()
        var onChange: () -> Unit = {}

        override fun setDetent(detent: Detent) { height = detent; onChange() }
        override fun startEditing(selection: Selection?) { edit.begin(); edit.selection = selection }
        override fun press(slot: Slot): Boolean { log += "press ${slot.label}"; return true }
        override fun release(slot: Slot) { if (!editing) log += "release ${slot.label}" }
        override fun hint(text: String, keep: Boolean) {}
    }

    private companion object {
        /** Everything that the deck has no business with fails. */
        fun nothing() = Proxy.newProxyInstance(Host::class.java.classLoader, arrayOf(Host::class.java)) { _, method, _ ->
            error("The deck called ${method.name}")
        } as Host
    }
}
