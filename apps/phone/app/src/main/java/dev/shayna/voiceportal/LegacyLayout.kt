package dev.shayna.voiceportal

import android.content.SharedPreferences
import org.json.JSONArray
import org.json.JSONObject

/**
 * The key layout as version 14 showed it, defaults included. This class only reads. The old keys have
 * to stay as they are, so that going back to version 14 finds its layout unchanged.
 */
internal class LegacyLayout(private val prefs: SharedPreferences) {
    /** False on a phone that never had an older version. */
    val exists: Boolean = KEYS.any(prefs::contains) || prefs.all.keys.any { it.startsWith("dock_") }

    /** The five first pad buttons, from before they could be moved. */
    val zones: List<Slot>
    /** The Aux grid: 16 keys, 4 columns. */
    val aux: List<Slot>

    init {
        var aux = slots("key_slots", AUX)
        var zones = slots("zone_slots", ZONES)
        if (exists && prefs.getInt("layout_version", 1) < 2) {
            // Version 14 did this at its first start and wrote the result. Here it is only worked out.
            // Keys that nobody changed get their new default. Pad buttons that were changed move into
            // Aux, because the pad buttons became Esc, Tab, STT and Enter.
            val grid = slots("key_slots", OLD_AUX)
            val untouched = BooleanArray(grid.size) { grid[it] == OLD_AUX[it] }
            val moved = grid.indices.map { if (untouched[it]) AUX[it] else grid[it] }.toMutableList()
            val pad = ZONES.toMutableList()
            slots("zone_slots", OLD_ZONES).forEachIndexed { i, zone ->
                if (zone == OLD_ZONES[i] || zone.steps.isEmpty()) return@forEachIndexed
                val free = moved.indices.reversed().firstOrNull { untouched[it] }
                if (free != null) { moved[free] = zone; untouched[free] = false } else pad[i] = zone
            }
            aux = moved; zones = pad
        }
        this.aux = aux; this.zones = zones
    }

    val panes: List<Slot> = slots("pane_slots", PANES)
    val prefix: Slot = slots("tmux_prefix", PREFIX)[0]

    /** Left, down, up, right, as they stood in the dock. */
    val arrows: List<Slot> = listOf(dock("arrow_left", key("←", 51)), dock("arrow_down", key("↓", 54)),
        dock("arrow_up", key("↑", 53)), dock("arrow_right", key("→", 52)))
    val modifiers: List<Slot> = MODIFIERS.map { dock("mod_" + it.label.lowercase(), it) }
    /** What the user put on the Aux toggle instead, or null if it still opened Aux. */
    val auxToggle: Slot? = dock("aux_toggle", AUX_TOGGLE).takeIf { it.steps.isNotEmpty() && it.steps != AUX_TOGGLE.steps }

    class Panel(val rows: Int, val columns: Int, val slots: List<Slot>)

    val panel: Panel = try {
        prefs.getString("keyboard_panel_v1", null)?.let(::JSONObject)?.let { stored ->
            val list = stored.getJSONArray("slots")
            Panel(stored.getInt("rows"), stored.getInt("columns"), List(list.length()) { SlotCodec.decode(list.getJSONObject(it)) })
                .also { require(it.rows > 0 && it.columns > 0) }
        }
    } catch (_: Exception) { null } ?: Panel(2, 6, PANEL)

    // Unreadable values gave the defaults in version 14 too.
    private fun slots(name: String, defaults: List<Slot>): List<Slot> = try {
        val stored = JSONArray(prefs.getString(name, null) ?: return defaults)
        if (stored.length() != defaults.size) defaults else defaults.indices.map { SlotCodec.decode(stored.getJSONObject(it)) }
    } catch (_: Exception) { defaults }

    private fun dock(name: String, default: Slot): Slot = try {
        prefs.getString("dock_$name", null)?.let { SlotCodec.decode(JSONObject(it)) } ?: default
    } catch (_: Exception) { default }

    companion object {
        /** Old layout keys that say someone used an older version. The dock keys start with "dock_". */
        private val KEYS = listOf("pad_buttons_v1", "zone_slots", "key_slots", "pane_slots", "tmux_prefix",
            "keyboard_panel_v1", "panel_open", "layout_version")

        private fun key(label: String, id: Int, mods: Int = 0) = Slot(label, listOf(BindingStep.Key(id, mods)))
        private fun modifier(label: String, mask: Int) = Slot(label, listOf(BindingStep.Modifier(mask)))
        private fun window(label: String, id: Int) = Slot(label, listOf(BindingStep.Preset("tmux.prefix"), BindingStep.Key(id)))

        val MODIFIERS = listOf(modifier("Ctrl", 1), modifier("Alt", 2), modifier("Shift", 4), modifier("Super", 8))
        val PANES = listOf(Slot("‹Pane", listOf(BindingStep.Preset("tmux.previousPane"))),
            Slot("Pane›", listOf(BindingStep.Preset("tmux.nextPane"))))
        val PREFIX = listOf(key("C-b", 2, 1))
        /** Esc, Tab, STT, Enter, then the corner. */
        val ZONES = listOf(key("Esc", 63), key("Tab", 61), key("STT", 60, 1), key("Enter", 62),
            Slot("R-click", listOf(BindingStep.Pointer(3))))
        private val AUX_TOGGLE = Slot("Aux", listOf(BindingStep.Local.AUX))
        private val AUX = listOf(key("S-Tab", 61, 4), window("Win‹", 16), window("Win›", 14), key("Bksp", 59),
            key("C+C", 3, 1), key("C+V", 22, 1), key("C+L", 12, 1), key("C+A", 1, 1),
            key("Delete", 58), key("Space", 60), key("Home", 49), key("End", 50),
            key("PgUp", 55), key("PgDn", 56), key("C+R", 18, 1), key("C+D", 4, 1))
        private val PANEL = listOf(key("/", 69), key("|", 70), key("−", 67), key("Home", 49),
            key("↑", 53), key("End", 50), key("Menu", 64), modifier("Shift", 4),
            modifier("Ctrl", 1), modifier("Alt", 2), modifier("Super", 8), key("←", 51),
            key("↓", 54), key("→", 52), key("Space", 60), key("Enter", 62))
        /** The defaults before layout version 2, to tell what nobody had changed. */
        private val OLD_AUX = listOf(key("Esc", 63), key("Tab", 61), key("Enter", 62), key("Bksp", 59),
            key("C+C", 3, 1), key("C+V", 22, 1), key("C+L", 12, 1), key("C+A", 1, 1),
            key("Delete", 58), key("Space", 60), key("Home", 49), key("End", 50),
            key("Left", 51), key("Up", 53), key("Down", 54), key("Right", 52))
        private val OLD_ZONES = listOf(key("Esc", 63), Slot("Pane→", listOf(BindingStep.Key(2, 1), BindingStep.Key(15))),
            key("Enter", 62), key("STT", 60, 1), Slot("R-click", listOf(BindingStep.Pointer(3))))
    }
}
