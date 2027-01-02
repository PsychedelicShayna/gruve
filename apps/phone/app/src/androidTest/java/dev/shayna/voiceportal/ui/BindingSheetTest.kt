package dev.shayna.voiceportal.ui

import android.content.Context
import android.content.SharedPreferences
import android.content.res.Configuration
import android.os.Handler
import android.os.Looper
import android.test.AndroidTestCase
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.widget.ScrollView
import android.widget.TextView
import dev.shayna.voiceportal.BindingStep
import dev.shayna.voiceportal.KeyMode
import dev.shayna.voiceportal.KeyRows
import dev.shayna.voiceportal.Slot
import java.lang.reflect.Proxy
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/** Goes through the binding sheet and the key picker by their buttons, with the real sheet and no activity. */
class BindingSheetTest : AndroidTestCase() {
    /** Whatever is not here may not be needed by the sheets. */
    private class FakeHost(override val context: Context, override val prefs: SharedPreferences) : Host by missing() {
        val engine = Engine(context, prefs)
        val stack = SheetStack(context)
        var asked: Selection? = null
        override val library get() = engine.library
        override val edit get() = engine.edit
        override val mic get() = engine.mic
        override val computers get() = engine.computers
        override var editing = true
        override val landscape = false
        override val hasComputer get() = false
        override fun openSheet(sheet: Sheet) = stack.open(sheet)
        override fun closeSheets() = stack.closeAll()
        override fun editBinding(selection: Selection) { asked = selection }

        private companion object {
            fun missing() = Proxy.newProxyInstance(Host::class.java.classLoader, arrayOf(Host::class.java)) { _, method, _ -> error("${method.name} is not here") } as Host
        }
    }

    private lateinit var prefs: SharedPreferences
    private lateinit var host: FakeHost
    private val results = mutableListOf<Slot>()
    private val esc = BindingStep.Key(63)
    private val tab = BindingStep.Key(61)

    override fun setUp() {
        super.setUp()
        prefs = context.getSharedPreferences("binding-sheet-test", 0)
        prefs.edit().clear().commit()
    }

    override fun tearDown() {
        prefs.edit().clear().commit()
        super.tearDown()
    }

    private fun onMain(action: () -> Unit) {
        var failure: Throwable? = null
        val done = CountDownLatch(1)
        Handler(Looper.getMainLooper()).post { try { host = FakeHost(context, prefs); action() } catch (e: Throwable) { failure = e } finally { done.countDown() } }
        assertTrue(done.await(20, TimeUnit.SECONDS))
        failure?.let { throw it }
    }

    private fun views(view: View = host.stack): List<View> = when {
        view.visibility != View.VISIBLE -> emptyList()
        view is ViewGroup -> listOf(view) + (0 until view.childCount).flatMap { views(view.getChildAt(it)) }
        else -> listOf(view)
    }
    private fun buttons() = views().filterIsInstance<KeyButton>()
    private fun button(label: String) = buttons().firstOrNull { it.label == label } ?: error("No “$label” in ${buttons().map { it.label }}")
    private fun tap(label: String) = button(label).let { assertTrue(label, it.isEnabled); it.performClick() }
    private fun key(id: Int) { (views().filterIsInstance<KeyPickerBoard>().single().viewOf(id) ?: error("no key $id")).performClick() }
    private fun texts() = views().filterIsInstance<TextView>().map { it.text.toString() }
    private fun fields() = views().filterIsInstance<Field>()

    private fun open(slot: Slot, reset: Slot? = null, keyOnly: Boolean = false, onRemove: (() -> Unit)? = null) =
        BindingSheet.open(host, BindingRequest("Bind", slot, reset, keyOnly, onRemove) { results += it })

    fun testAKeyIsChosenAndSavedFromThePicker() = onMain {
        open(Slot("Esc", listOf(esc)))
        tap("Esc")
        // It opens where the key is, and stays open for as many tries as wanted.
        key(61); key(85)
        assertTrue(texts().any { "comma" in it && "ID 85" in it })
        tap("Ctrl"); tap("Navigation"); key(53)
        assertTrue("Ctrl+↑" in texts())
        assertEquals(0, results.size)
        tap("Save")
        assertEquals(listOf(Slot("Ctrl+↑", listOf(BindingStep.Key(53, 1)))), results)
        assertFalse(host.stack.isOpen)
    }

    fun testStepsAreAddedOrderedAndRemoved() = onMain {
        open(Slot(""))
        tap("Key")
        assertFalse(button("Save").isEnabled)
        key(63)
        host.stack.back()
        tap("Pointer")
        buttons().first { it.label == "Middle" }.performClick()
        tap("Text"); fields().single().text = "hi"
        // With more than one step the button leads back to the list.
        tap("Done")
        tap("Phone action"); tap("Open Mic")
        tap("Modifier"); tap("Alt"); tap("Shift"); tap("Alt"); tap("Done")
        assertEquals(listOf("1. Esc", "2. Middle click", "3. “hi”", "4. Open Mic", "5. Shift"), buttons().filter { it.shape == Shape.TILE }.map { it.label })

        buttons().last { it.label == "≡" }.performClick()
        buttons().first { it.label == "×" }.performClick()
        tap("Put back Esc")
        buttons().last { it.label == "×" }.performClick()
        tap("Save")
        assertEquals(listOf(Slot("Esc", listOf(esc, BindingStep.Pointer(2), BindingStep.Text("hi"), BindingStep.Modifier(4)))), results)
    }

    fun testGoingBackAsksOnlyIfSomethingChanged() = onMain {
        val slot = Slot("Two", listOf(esc, tab))
        open(slot)
        host.stack.back()
        assertFalse(host.stack.isOpen)

        open(slot)
        tap("1. Esc"); key(62)
        host.stack.back(); host.stack.back()
        assertTrue(host.stack.isOpen)
        host.stack.back()
        assertTrue("Back from the question goes on with the binding", "1. ⏎" in buttons().map { it.label })
        host.stack.back(); tap("Discard")
        assertFalse(host.stack.isOpen)
        assertEquals(0, results.size)

        open(slot)
        tap("1. Esc"); key(62)
        host.stack.back(); host.stack.back(); tap("Save")
        assertEquals(listOf(Slot("Two", listOf(BindingStep.Key(62), tab))), results)
        assertFalse(host.stack.isOpen)
    }

    fun testLabelResetAndRemove() = onMain {
        var gone = 0
        open(Slot("Leave", listOf(tab)), reset = Slot("Esc", listOf(esc)), onRemove = { gone++ })
        tap("Label it “Tab”")
        assertEquals("Tab", fields().single().text)
        fields().single().text = "Mine"
        tap("Reset to default")
        assertEquals("Esc", fields().single().text)
        assertTrue(buttons().none { it.label == "Reset to default" })
        tap("Save")
        assertEquals(listOf(Slot("Esc", listOf(esc))), results)

        host.editing = false
        open(Slot("Leave", listOf(tab)), onRemove = { gone++ })
        tap("Remove")
        assertEquals(0, gone)
        tap("Remove")
        assertEquals(1, gone)
        assertFalse(host.stack.isOpen)
        assertEquals(1, results.size)
    }

    fun testAHostActionCanBeTyped() = onMain {
        open(Slot(""))
        tap("Host action")
        assertFalse(button("Save").isEnabled)
        fields().single().text = "two words"
        assertEquals("Only letters, digits, - and _", fields().single().error)
        // It cannot be saved, and the binding with the step in it says why.
        tap("Save")
        assertTrue("Only letters, digits, - and _." in texts())
        assertEquals(Look.DANGER, button("two words").look)
        tap("two words")
        fields().single().text = "lights-off"
        assertNull(fields().single().error)
        tap("Save")
        assertEquals(listOf(Slot("lights-off", listOf(BindingStep.Action("lights-off")))), results)
    }

    fun testPresetsAreMadeUsedAndEdited() = onMain {
        open(Slot("Go", listOf(esc, tab)))
        tap("Save as preset")
        fields().single().text = "tmux.mine"; tap("Save preset")
        assertTrue(fields().single().error!!.contains("tmux."))
        fields().single().text = "Leave"; tap("Save preset")
        assertEquals(listOf(esc, tab), host.library.find("Leave")!!.steps)
        tap("Save")
        assertEquals(listOf(Slot("Go", listOf(BindingStep.Preset("Leave")))), results)

        open(results.single())
        tap("Leave"); tap("Edit"); // the first is the tmux prefix
        assertEquals(Selection.Setting.TMUX_PREFIX, host.asked)
        // Nothing was changed yet, so the sheet made way for that of the prefix.
        assertFalse(host.stack.isOpen)

        open(results.single())
        tap("Leave")
        buttons().last { it.label == "Edit" }.performClick()
        tap("Preset"); tap("Leave")
        tap("Save")
        assertTrue(texts().any { "run itself" in it })
        buttons().last { it.label == "×" }.performClick()
        buttons().last { it.label == "×" }.performClick()
        tap("Save")
        assertEquals(listOf(esc), host.library.find("Leave")!!.steps)
        tap("Use a copy of its steps instead")
        tap("Save")
        assertEquals(Slot("Go", listOf(esc)), results.last())
    }

    fun testThePrefixIsOneKey() = onMain {
        val prefix = Slot("C-b", listOf(BindingStep.Key(2, 1)))
        open(prefix, reset = prefix, keyOnly = true)
        assertTrue(fields().isEmpty())
        key(1)
        tap("Default: Ctrl+B"); key(19)
        tap("Save")
        assertEquals(listOf(Slot("Ctrl+S", listOf(BindingStep.Key(19, 1)))), results)
        assertFalse(host.stack.isOpen)
    }

    fun testAStepCanKeepAKeyDown() = onMain {
        open(Slot("Hold", listOf(BindingStep.Key(109, 0, KeyMode.PRESS), esc)))
        tap("1. Left Ctrl")
        assertTrue((buttons().first { it.label == "Press and keep down" } as Chip).on)
        key(111); tap("Let go"); tap("Done")
        tap("Save")
        assertEquals(BindingStep.Key(111, 0, KeyMode.RELEASE), results.single().steps[0])
    }

    fun testAStepIsDraggedToAnotherPlace() = onMain {
        open(Slot("Macro", listOf(esc, tab, BindingStep.Text("a"))))
        measure(360, 640)
        val handles = buttons().filter { it.label == "≡" }
        val start = 300f
        fun touch(action: Int, y: Float) = MotionEvent.obtain(0, 0, action, 5f, y, 0).let { handles[0].onTouchEvent(it); it.recycle() }
        // The rows are 60 dp apart, so this is nearer to the second place than to the first or third.
        val below = start + 80 * context.resources.displayMetrics.density
        touch(MotionEvent.ACTION_DOWN, start)
        touch(MotionEvent.ACTION_MOVE, (start + below) / 2)
        touch(MotionEvent.ACTION_MOVE, below)
        touch(MotionEvent.ACTION_UP, below)
        assertEquals(listOf("1. Tab", "2. Esc", "3. “a”"), buttons().filter { it.shape == Shape.TILE }.map { it.label })
        tap("Save")
        assertEquals(listOf(tab, esc, BindingStep.Text("a")), results.single().steps)
    }

    private fun measure(width: Int, height: Int) {
        val density = context.resources.displayMetrics.density
        fun exactly(dp: Int) = View.MeasureSpec.makeMeasureSpec((dp * density).toInt(), View.MeasureSpec.EXACTLY)
        host.stack.setEdges(Box(0, (24 * density).toInt(), 0, (24 * density).toInt()))
        host.stack.measure(exactly(width), exactly(height))
        host.stack.layout(0, 0, host.stack.measuredWidth, host.stack.measuredHeight)
    }

    /** At the sizes of a small and a large phone, upright and turned while the sheet is open. */
    fun testThePickerFitsAndItsKeysAreLargeEnough() = onMain {
        val density = context.resources.displayMetrics.density
        fun bottom(view: View): Int = if (view === host.stack) 0 else view.top + bottom(view.parent as View)
        for ((width, height) in listOf(360 to 640, 411 to 891, 780 to 360)) for (section in KeyRows.sections.keys) {
            KeyPicker(host, "Key", null) {}.open()
            tap(section)
            host.stack.dispatchConfigurationChanged(Configuration().apply {
                orientation = if (width > height) Configuration.ORIENTATION_LANDSCAPE else Configuration.ORIENTATION_PORTRAIT
            })
            measure(width, height)
            for (button in buttons()) assertTrue("$section ${button.label} ${button.width}×${button.height} at $width×$height",
                button.width >= 48 * density - 1 && button.height >= 48 * density - 1)
            val done = button("Done")
            assertTrue("The button at the end is visible at $width×$height", bottom(done) + done.height <= host.stack.height)
            val keys = views().filterIsInstance<ScrollView>().single()
            assertTrue("$section shows ${keys.height} of its keys at $width×$height", keys.height >= 100 * density - 1)
            host.stack.closeAll()
        }
    }
}
