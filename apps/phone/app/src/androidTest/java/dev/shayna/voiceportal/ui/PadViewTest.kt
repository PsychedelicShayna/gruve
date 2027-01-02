package dev.shayna.voiceportal.ui

import android.content.SharedPreferences
import android.test.AndroidTestCase
import android.view.MotionEvent
import dev.shayna.voiceportal.BindingLibrary
import dev.shayna.voiceportal.BindingStep
import dev.shayna.voiceportal.DeckStore
import dev.shayna.voiceportal.PadButton
import dev.shayna.voiceportal.PadStore
import dev.shayna.voiceportal.PhoneAction
import dev.shayna.voiceportal.Remote
import dev.shayna.voiceportal.RemoteHooks
import dev.shayna.voiceportal.Slot
import dev.shayna.voiceportal.StripSide
import dev.shayna.voiceportal.UiState
import dev.shayna.voiceportal.VoiceStore
import java.lang.reflect.Proxy

/**
 * Real touch events on the trackpad, down to the layout and the calls to [Host]. What the fingers mean
 * is tested in protocol-test. There is no computer here, so nothing moves a pointer. The view is not in
 * a window either: a hold is noticed by the next touch event instead of by the timer.
 */
class PadViewTest : AndroidTestCase() {
    private lateinit var prefs: SharedPreferences
    private lateinit var edit: EditSession
    private lateinit var pad: PadView
    private val fired = ArrayList<String>()
    private val bound = ArrayList<Selection>()
    private val told = ArrayList<String>()
    private var time = 1_000L
    private var downAt = 0L
    private val density get() = context.resources.displayMetrics.density

    override fun setUp() {
        super.setUp()
        prefs = context.getSharedPreferences("pad-view-test", 0)
        prefs.edit().clear().commit()
        edit = EditSession(PadStore(prefs), DeckStore(prefs), VoiceStore(prefs))
        edit.changePad(listOf(button(1, "Esc", .25f, .25f), button(2, "Tab", .25f, .5f), button(3, "", .25f, .5f)))
        val remote = Remote(prefs, BindingLibrary(prefs) { edit.deck.prefix }, object : RemoteHooks {
            override fun onRemoteChanged() = Unit
            override fun onRemoteMessage(text: String) { told += text }
            override fun onPhoneAction(action: PhoneAction) = Unit
        })
        val ui = UiState(prefs)
        // Only what the trackpad may use. Anything else fails the test.
        val host = Proxy.newProxyInstance(Host::class.java.classLoader, arrayOf(Host::class.java)) { _, method, arguments ->
            when (method.name) {
                "getContext" -> context
                "getUi" -> ui
                "getRemote" -> remote
                "getEdit" -> edit
                "getEditing" -> edit.active
                "getLandscape" -> false
                "fire" -> fired.add((arguments[0] as Slot).label)
                "commitTyping", "hint" -> Unit
                "editBinding" -> { bound += arguments[0] as Selection; Unit }
                // In this order, as MainActivity does it.
                "startEditing" -> { pad.settle(); edit.begin(); edit.selection = arguments[0] as Selection?; Unit }
                "stopEditing" -> { pad.settle(); edit.end() }
                else -> error("The trackpad called ${method.name}")
            }
        } as Host
        pad = PadView(host)
        pad.layout(0, 0, (320 * density).toInt(), (640 * density).toInt())
    }

    override fun tearDown() {
        prefs.edit().clear().commit()
        super.tearDown()
    }

    private fun button(id: Long, label: String, x: Float, y: Float) =
        PadButton(id, x, y, .25f, .125f, Slot(label, listOf(BindingStep.Key(62))))

    /** [x] and [y] are parts of the trackpad. */
    private fun touch(action: Int, x: Float, y: Float) {
        if (action == MotionEvent.ACTION_DOWN) downAt = time
        val event = MotionEvent.obtain(downAt, time, action, x * pad.width, y * pad.height, 0)
        assertTrue(pad.onTouchEvent(event))
        event.recycle()
        time += 16
    }

    private fun tap(x: Float, y: Float) { touch(MotionEvent.ACTION_DOWN, x, y); touch(MotionEvent.ACTION_UP, x, y) }
    private fun hold(x: Float, y: Float) {
        touch(MotionEvent.ACTION_DOWN, x, y)
        time += 500
        touch(MotionEvent.ACTION_MOVE, x, y)
        touch(MotionEvent.ACTION_UP, x, y)
    }
    private fun drag(x: Float, y: Float, dx: Float, dy: Float) {
        touch(MotionEvent.ACTION_DOWN, x, y)
        for (i in 1..4) touch(MotionEvent.ACTION_MOVE, x + dx * i / 4, y + dy * i / 4)
        touch(MotionEvent.ACTION_UP, x + dx, y + dy)
    }
    private fun place(id: Long) = edit.pad.first { it.id == id }.run { listOf(x, y, width, height) }

    fun testButtonsFireOnTheLift() {
        touch(MotionEvent.ACTION_DOWN, .3f, .3f)
        assertTrue(fired.isEmpty())
        touch(MotionEvent.ACTION_UP, .3f, .3f)
        assertEquals(listOf("Esc"), fired.toList())
        drag(.3f, .3f, .3f, 0f)
        assertEquals(1, fired.size)
        // The slide wanted the pointer, and there is no computer.
        assertEquals(1, told.size)
        tap(.8f, .8f)
        assertEquals(1, fired.size)
    }

    fun testAButtonAtTheEdgeIsAButtonAllOver() {
        edit.changePad(listOf(button(1, "Esc", .75f, .25f)))
        // On the strip's side of the button, and beside the strip.
        tap(.98f, .3f)
        assertEquals(listOf("Esc"), fired.toList())
        tap(.8f, .3f)
        assertEquals(2, fired.size)
        // The strip above and below the button fires nothing.
        tap(.98f, .8f)
        assertEquals(2, fired.size)
        UiState(prefs).stripSide = StripSide.OFF
        tap(.98f, .3f)
        assertEquals(3, fired.size)
        UiState(prefs).stripSide = StripSide.RIGHT
        edit.begin()
        tap(.98f, .3f)
        assertEquals(Selection.Pad(1), edit.selection)
    }

    fun testHoldingAButtonSelectsItWithoutMovingIt() {
        val before = edit.pad
        touch(MotionEvent.ACTION_DOWN, .3f, .3f)
        time += 500
        touch(MotionEvent.ACTION_MOVE, .3f, .3f)
        assertTrue(edit.active)
        assertEquals(Selection.Pad(1), edit.selection)
        touch(MotionEvent.ACTION_MOVE, .6f, .6f)
        touch(MotionEvent.ACTION_UP, .6f, .6f)
        assertEquals(before, edit.pad)
        assertEquals(Selection.Pad(1), edit.selection)
        assertTrue(fired.isEmpty() && bound.isEmpty())
    }

    fun testArrangingIsOneStepPerGesture() {
        edit.begin()
        drag(.3f, .3f, .25f, .125f)
        assertEquals(listOf(.5f, .375f, .25f, .125f), place(1))
        // The corner of the button that is selected now.
        drag(.75f, .5f, .125f, .0625f)
        assertEquals(listOf(.5f, .375f, .375f, .1875f), place(1))
        assertTrue(fired.isEmpty())
        edit.undo()
        assertEquals(listOf(.5f, .375f, .25f, .125f), place(1))
        edit.undo()
        assertEquals(listOf(.25f, .25f, .25f, .125f), place(1))
        assertFalse(edit.canUndo)
        edit.redo(); edit.redo()
        assertEquals(listOf(.5f, .375f, .375f, .1875f), place(1))
    }

    fun testCoveredButtonsAndEmptySpace() {
        edit.begin()
        tap(.3f, .55f)
        assertEquals(Selection.Pad(3), edit.selection)
        tap(.3f, .55f)
        assertEquals(Selection.Pad(2), edit.selection)
        hold(.3f, .55f)
        assertEquals(listOf<Selection>(Selection.Pad(2)), bound.toList())

        tap(.8f, .8f)
        assertNull(edit.selection)
        hold(.5f, .8f)
        val new = edit.pad.last()
        assertEquals(4, edit.pad.size)
        assertEquals(Selection.Pad(new.id), edit.selection)
        assertTrue(new.slot.steps.isEmpty() && new.id > 3)
        edit.undo()
        assertEquals(3, edit.pad.size)
        assertNull(edit.selection)

        // A selected key of the deck counts as a selection too.
        edit.selection = Selection.Pinned(0)
        tap(.8f, .8f)
        assertTrue(edit.active && edit.selection == null)
        tap(.8f, .8f)
        assertFalse(edit.active)
    }
}
