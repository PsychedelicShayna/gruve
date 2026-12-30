package dev.shayna.voiceportal

import android.content.SharedPreferences
import org.json.JSONArray
import org.json.JSONObject

/**
 * Persisted definitions and live tmux presets, resolved atomically before any action is sent.
 *
 * The first read copies what version 14 saved to a key of its own. The old key stays as it was, for
 * someone who goes back to that version.
 */
class BindingLibrary(private val preferences: SharedPreferences, private val prefix: () -> Slot) {
    data class Entry(val name: String, val steps: List<BindingStep>, val builtIn: Boolean = false)

    private fun builtIns() = listOf(
        Entry("tmux.prefix", prefix().steps, true),
        Entry("tmux.nextPane", listOf(BindingStep.Preset("tmux.prefix"), BindingStep.Key(15)), true),
        Entry("tmux.previousPane", listOf(BindingStep.Preset("tmux.prefix"), BindingStep.Key(66),
            BindingStep.Text("select-pane -t :.-"), BindingStep.Key(62)), true),
    )

    private fun raw(): String? = preferences.getString(STORAGE_KEY, null)
        ?: preferences.getString(OLD_KEY, null)?.also { preferences.edit().putString(STORAGE_KEY, it).apply() }

    /** Unreadable definitions count as none, and stay stored until the user saves one. */
    private fun stored(): List<Entry> = try { raw()?.let(::decode) ?: emptyList() } catch (_: Exception) { emptyList() }

    private fun decode(raw: String): List<Entry> {
        val array = JSONArray(raw)
        return List(array.length()) { index ->
            val row = array.getJSONObject(index)
            Entry(row.getString("name"), SlotCodec.decode(row.getJSONObject("binding")).steps)
        }.also { entries ->
            require(entries.map { it.name }.distinct().size == entries.size) { "Duplicate stored preset name" }
            require(entries.none { it.name.startsWith("tmux.") }) { "Stored preset uses a reserved tmux name" }
        }
    }

    fun entries(): List<Entry> = builtIns() + stored()
    fun find(name: String): Entry? = entries().firstOrNull { it.name == name }

    fun save(name: String, steps: List<BindingStep>) {
        require(name.isNotBlank() && name == name.trim()) { "Preset name must not be empty or have surrounding spaces" }
        require(!name.startsWith("tmux.")) { "Names starting with tmux. are reserved" }
        val current = stored()
        val candidate = current.filterNot { it.name == name } + Entry(name, steps.toList())
        val definitions = (builtIns() + candidate).associateBy { it.name }
        // Replacing a definition can introduce a cycle into any other definition.
        definitions.values.forEach { resolve(it.steps, definitions, listOf(it.name)) }
        val serialized = JSONArray().apply {
            candidate.forEach { entry -> put(JSONObject().put("name", entry.name)
                .put("binding", SlotCodec.encode(Slot(entry.name, entry.steps)))) }
        }
        check(preferences.edit().putString(STORAGE_KEY, serialized.toString()).commit()) {
            "Could not persist preset; binding was not changed"
        }
    }

    fun expand(steps: List<BindingStep>): List<BindingStep> =
        resolve(steps, entries().associateBy { it.name }, emptyList())

    private fun resolve(steps: List<BindingStep>, definitions: Map<String, Entry>, path: List<String>): List<BindingStep> {
        // Explicit traversal avoids a call-stack limit for deep (but valid) user definitions.
        data class Frame(val steps: List<BindingStep>, var index: Int, val name: String?)
        val stack = java.util.ArrayDeque<Frame>()
        val active = path.toMutableList()
        val result = ArrayList<BindingStep>()
        stack.addLast(Frame(steps, 0, null))
        while (stack.isNotEmpty()) {
            val frame = stack.getLast()
            if (frame.index == frame.steps.size) {
                stack.removeLast()
                if (frame.name != null) active.removeAt(active.lastIndex)
                continue
            }
            val step = frame.steps[frame.index++]
            SlotCodec.validate(step)
            if (step is BindingStep.Preset) {
                require(step.name !in active) { "Preset cycle: ${(active + step.name).joinToString(" → ")}" }
                val entry = definitions[step.name] ?: throw IllegalArgumentException("Missing preset: ${step.name}")
                active.add(step.name)
                stack.addLast(Frame(entry.steps, 0, step.name))
            } else result.add(step)
        }
        return result
    }

    companion object {
        private const val STORAGE_KEY = "binding_library_v2"
        private const val OLD_KEY = "binding_library_v1"
    }
}
