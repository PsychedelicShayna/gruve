package dev.shayna.voiceportal

import android.content.ComponentName
import android.content.Context
import android.content.ContextWrapper
import android.content.Intent
import android.content.SharedPreferences
import android.graphics.Bitmap
import android.graphics.Canvas
import android.os.Bundle
import android.test.InstrumentationTestCase
import android.test.UiThreadTest
import android.view.View.MeasureSpec
import dev.shayna.voiceportal.ui.Selection
import dev.shayna.voiceportal.ui.VoiceGroup
import org.json.JSONArray
import org.json.JSONObject

/**
 * Starts the real [MainActivity] on what may be stored on a phone. It gets preferences of its own: the
 * ones of the installed app are neither read nor written. The activity is created but not resumed, so
 * it connects to nothing and records nothing.
 */
class StartTest : InstrumentationTestCase() {
    private lateinit var prefs: SharedPreferences
    private lateinit var context: Context

    override fun setUp() {
        super.setUp()
        val real = instrumentation.targetContext
        prefs = real.getSharedPreferences("start-test", 0)
        prefs.edit().clear().commit()
        context = object : ContextWrapper(real) {
            override fun getApplicationContext(): Context = this
            override fun getSharedPreferences(name: String, mode: Int): SharedPreferences {
                assertEquals("The app has one preferences file", "settings", name)
                return prefs
            }
        }
    }

    override fun tearDown() {
        prefs.edit().clear().commit()
        super.tearDown()
    }

    private fun key(label: String, id: Int, mods: Int = 0) = Slot(label, listOf(BindingStep.Key(id, mods)))
    private fun json(slots: List<Slot>) = JSONArray().apply { slots.forEach { put(SlotCodec.encode(it)) } }.toString()

    private fun start(saved: Bundle? = null): MainActivity {
        val intent = Intent(Intent.ACTION_MAIN).setClassName(instrumentation.targetContext, MainActivity::class.java.name)
        // The real entry of the manifest. Android reads the icon and the theme from it while the window is made.
        val real = instrumentation.targetContext
        val info = real.packageManager.getActivityInfo(ComponentName(real, MainActivity::class.java), 0)
        val app = instrumentation.newActivity(MainActivity::class.java, context, null, null, intent, info, "", null, null, null)
        instrumentation.callActivityOnCreate(app, saved)
        return app as MainActivity
    }

    /** Creates the activity, and draws every face, edit mode and the binding sheet of each kind of place. */
    private fun startAndLookAtEverything(): MainActivity {
        val app = start()
        look(app)
        for (face in FaceId.entries) { app.showFace(face, Detent.OPEN); look(app) }
        app.showFace(FaceId.KEYS, Detent.PEEK)
        app.startEditing(null)
        look(app)
        val places = listOfNotNull(app.edit.pad.firstOrNull()?.let { Selection.Pad(it.id) }, Selection.Pinned(0), Selection.Key(0, 0),
            Selection.Voice(VoiceGroup.PRIMARY, 0), Selection.Setting.TMUX_PREFIX, Selection.Setting.NEXT_PANE)
        for (place in places) {
            app.editBinding(place)
            look(app)
            app.onBackPressed()
        }
        app.stopEditing()
        assertFalse(app.editing)
        return app
    }

    private fun look(app: MainActivity) {
        val density = app.resources.displayMetrics.density
        val width = (360 * density).toInt(); val height = (780 * density).toInt()
        val screen = app.window.decorView
        screen.measure(MeasureSpec.makeMeasureSpec(width, MeasureSpec.EXACTLY), MeasureSpec.makeMeasureSpec(height, MeasureSpec.EXACTLY))
        screen.layout(0, 0, width, height)
        val picture = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
        screen.draw(Canvas(picture))
        picture.recycle()
    }

    @UiThreadTest
    fun testFreshInstall() {
        val app = startAndLookAtEverything()
        assertFalse(app.hasComputer)
        assertEquals(FaceId.KEYS, app.face)
        assertEquals(Detent.PEEK, app.detent)
        assertEquals(DeckStore(prefs).defaults(), app.edit.deck)
        assertEquals(emptyList<String>(), app.computers.names)
        // Nothing is stored under a name of the old layout, so a later start is not taken for an upgrade.
        assertEquals(emptySet<String>(), prefs.all.keys intersect OLD_LAYOUT)
    }

    @UiThreadTest
    fun testUpgradeFromVersion14() {
        val pad = listOf(PadButton(1, .1f, .1f, .2f, .15f, key("Esc", 63)), PadButton(7, .4f, .5f, .3f, .2f,
            Slot("Clear", listOf(BindingStep.Key(12, 1), BindingStep.Text("ls"), BindingStep.Preset("mine")))))
        val aux = List(16) { key("aux $it", it + 1) }
        prefs.edit().putInt("layout_version", 2)
            .putString("host", "192.0.2.7").putInt("port", 47225).putString("token", "audio").putString("server_pin", "a".repeat(64))
            .putString("input_host", "192.0.2.7").putInt("input_port", 47230).putString("input_token", "b".repeat(32))
            .putString("computer_name", "desk")
            .putString("computers_v1", """{"desk":{"host":"192.0.2.7","port":47225,"token":"audio","server_pin":"${"a".repeat(64)}",
                "input_host":"192.0.2.7","input_port":47230,"input_token":"${"b".repeat(32)}"},"laptop":{"host":"192.0.2.8","port":47225,"token":"x"}}""")
            .putBoolean("voice_enabled", false).putBoolean("muted", true).putBoolean("visualization", false)
            .putInt("source_choice", 2).putInt("spectrum_seconds", 20).putFloat("sensitivity", 1.7f).putInt("paste_method", 1)
            .putString("pad_buttons_v1", PadButtonLayout.encode(pad)).putString("key_slots", json(aux))
            .putString("zone_slots", json(List(5) { key("zone $it", it + 30) }))
            .putString("pane_slots", json(listOf(key("before", 16), key("after", 17))))
            .putString("tmux_prefix", json(listOf(key("Ctrl+A", 1, 1))))
            .putString("dock_mod_super", SlotCodec.encode(Slot("Win", listOf(BindingStep.Modifier(8)))).toString())
            .putString("keyboard_panel_v1", JSONObject().put("rows", 2).put("columns", 5)
                .put("slots", JSONArray(json(List(10) { key("panel $it", it + 40) }))).toString())
            .putString("binding_library_v1", """[{"name":"mine","binding":{"label":"mine","steps":[{"type":"key","key":9}]}}]""")
            .putBoolean("panel_open", true).commit()
        val before = prefs.all

        val app = startAndLookAtEverything()
        assertTrue(app.hasComputer)
        assertEquals("desk", app.computers.current)
        assertEquals(listOf("desk", "laptop"), app.computers.names)
        assertEquals("b".repeat(32), app.computers.active.inputToken)
        assertEquals(1.7f, app.ui.speed)
        assertEquals(pad, app.edit.pad)
        assertEquals(listOf("Arrows", "Aux", "Panel"), app.edit.deck.pages.map { it.name })
        assertEquals(aux, app.edit.deck.pages[1].slots)
        assertEquals("Win", app.edit.deck.pinned[3]?.label)
        assertEquals(listOf(BindingStep.Key(9)), app.library.expand(listOf(BindingStep.Preset("mine"))))

        // Also after a change to everything, all of it is still there for version 14.
        app.edit.changePad(app.edit.pad.drop(1))
        app.edit.rebind(Selection.Key(1, 0), key("new", 5))
        app.edit.save()
        for ((name, value) in before) if (name != "computers_v1") assertEquals(name, value, prefs.all[name])
        assertEquals("new", DeckStore(prefs).load().pages[1].slots[0]?.label)
    }

    @UiThreadTest
    fun testUnreadableDataStillStarts() {
        val names = listOf("computers_v1", "deck_v1", "pad_buttons_v2", "voice_v1", "binding_library_v2") + OLD_JSON
        for (value in listOf("", "{", "[]", "{}", "null", "7", "[null]", "[{}]", """{"desk":5}""", """{"rows":-1,"columns":0,"slots":[]}""",
            """{"pinned":[],"pages":[]}""", """[{"id":1,"x":9,"y":0,"width":1,"height":1,"slot":{}}]""",
            """{"label":"x","steps":[{"type":"unknown"}]}""")) {
            for (computer in listOf(false, true)) {
                prefs.edit().clear().commit()
                val edit = prefs.edit().putString("sources_v2", value).putString("computer_name", value)
                if (computer) edit.putString("host", "192.0.2.7").putString("token", "t")
                names.forEach { edit.putString(it, value) }
                edit.commit()
                try {
                    val app = start()
                    look(app)
                    for (face in FaceId.entries) { app.showFace(face, Detent.OPEN); look(app) }
                    assertTrue(app.edit.deck.pages.isNotEmpty())
                    app.edit.save()
                } catch (error: Exception) {
                    throw AssertionError("Stored as $value: $error", error)
                }
                // What could not be read is not thrown away either. The list of computers is rebuilt around the active one.
                for (name in names - "computers_v1") assertEquals("$name = $value", value, prefs.getString(name, null))
            }
        }
    }

    @UiThreadTest
    fun testUnreadableDataCanBeReplaced() {
        prefs.edit().apply { (OLD_JSON + "deck_v1" + "pad_buttons_v2" + "voice_v1" + "binding_library_v2").forEach { putString(it, "{") } }.commit()
        val app = startAndLookAtEverything()
        app.edit.rebind(Selection.Pinned(0), key("new", 5))
        app.edit.save()
        assertEquals("new", DeckStore(prefs).load().pinned[0]?.label)
        assertEquals("{", prefs.getString("pad_buttons_v2", null))
        app.library.save("mine", listOf(BindingStep.Key(4)))
        assertNotNull(app.library.find("mine"))
    }

    /** Android took the app away while it was in the background, and starts it again. */
    @UiThreadTest
    fun testStartsWhereItWasLeft() {
        val first = start()
        first.startEditing(null)
        first.edit.changePad(emptyList())
        first.stopEditing()
        first.showFace(FaceId.MIC, Detent.OPEN)
        val second = start(Bundle())
        look(second)
        assertEquals(FaceId.MIC, second.face)
        assertEquals(Detent.OPEN, second.detent)
        assertEquals(emptyList<PadButton>(), second.edit.pad)
        assertFalse(second.edit.canUndo)
    }

    private companion object {
        val OLD_JSON = listOf("pad_buttons_v1", "zone_slots", "key_slots", "pane_slots", "tmux_prefix", "dock_arrow_left", "dock_arrow_down",
            "dock_arrow_up", "dock_arrow_right", "dock_aux_toggle", "dock_mod_ctrl", "dock_mod_alt", "dock_mod_shift", "dock_mod_super",
            "keyboard_panel_v1", "binding_library_v1")
        val OLD_LAYOUT = OLD_JSON.toSet() + "panel_open" + "layout_version"
    }
}
