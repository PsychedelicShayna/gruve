package dev.shayna.voiceportal

import org.json.JSONArray
import org.json.JSONObject

/**
 * Stored form of a [Slot]. A step of an unknown type or an unknown phone action becomes
 * [BindingStep.Unknown] instead of an error: one button from a newer version must not discard the
 * whole layout it is stored in. A known step with impossible values is still an error.
 */
object SlotCodec {
    fun encode(slot: Slot): JSONObject = JSONObject().put("label", slot.label)
        .put("steps", JSONArray().apply { slot.steps.forEach { put(encodeStep(it)) } })

    private fun encodeStep(step: BindingStep): JSONObject = if (step is BindingStep.Unknown) JSONObject(step.json) else JSONObject().apply {
        when (step) {
            is BindingStep.Key -> { put("type", "key"); put("key", step.key); put("mods", step.mods); put("mode", step.mode.wire) }
            is BindingStep.Text -> { put("type", "text"); put("value", step.value) }
            is BindingStep.Action -> { put("type", "action"); put("name", step.name) }
            is BindingStep.Preset -> { put("type", "preset"); put("name", step.name) }
            is BindingStep.Modifier -> { put("type", "modifier"); put("mask", step.mask) }
            is BindingStep.Pointer -> { put("type", "pointer"); put("button", step.button); put("mode", step.mode.wire) }
            is BindingStep.Local -> { put("type", "local"); put("name", step.name) }
            BindingStep.Keyboard -> put("type", "keyboard")
            is BindingStep.Unknown -> Unit
        }
    }

    fun validate(step: BindingStep) {
        when (step) {
            is BindingStep.Key -> require(step.key in 1..KeyCatalog.maxId && step.mods in 0..15) { "Invalid key or modifier mask" }
            is BindingStep.Action -> require(step.name.length in 1..PortalProtocol.MAX_ACTION_NAME &&
                step.name.all { it in 'a'..'z' || it in 'A'..'Z' || it in '0'..'9' || it == '_' || it == '-' }) {
                "Host action needs 1–64 letters, digits, underscores or hyphens"
            }
            is BindingStep.Preset -> require(step.name.isNotBlank()) { "Preset name is empty" }
            is BindingStep.Modifier -> require(step.mask in 1..15) { "Select at least one sticky modifier" }
            is BindingStep.Pointer -> require(step.button in 1..3) { "Invalid pointer button" }
            else -> Unit
        }
    }

    fun decode(value: JSONObject): Slot {
        val steps = if (value.has("steps")) {
            val array = value.getJSONArray("steps")
            List(array.length()) { index ->
                val row = array.getJSONObject(index)
                fun mode(): KeyMode = KeyMode.entries.firstOrNull { it.wire == row.optInt("mode", 0) }
                    ?: throw IllegalArgumentException("Unknown key mode")
                val step = when (row.getString("type")) {
                    "key" -> BindingStep.Key(row.getInt("key"), row.optInt("mods", 0), mode())
                    "text" -> BindingStep.Text(row.getString("value"))
                    "action" -> BindingStep.Action(row.getString("name"))
                    "preset" -> BindingStep.Preset(row.getString("name"))
                    "modifier" -> BindingStep.Modifier(row.getInt("mask"))
                    "pointer" -> BindingStep.Pointer(row.getInt("button"), mode())
                    "local" -> row.getString("name").let { name -> BindingStep.Local.entries.firstOrNull { it.name == name } }
                        ?: BindingStep.Unknown(row.toString())
                    "keyboard" -> BindingStep.Keyboard
                    else -> BindingStep.Unknown(row.toString())
                }
                validate(step)
                step
            }
        } else legacy(value)
        return Slot(value.getString("label"), steps)
    }

    /** Old fields had precedence, not additive semantics; migrate the exact active definition. */
    private fun legacy(value: JSONObject): List<BindingStep> {
        val key = value.optInt("key", 0)
        val mods = value.optInt("mods", 0)
        val second = value.optInt("key2", 0)
        val secondMods = value.optInt("mods2", 0)
        require(key in 0..70 || key in listOf(-1, -2, -4, -8, -101, -102, -103, -200, -201))
        require(mods in 0..15 && second in 0..70 && secondMods in 0..15)
        val sequence = value.optJSONArray("sequence")?.let { array ->
            List(array.length()) { index ->
                val row = array.getJSONObject(index)
                BindingStep.Key(row.getInt("key"), row.optInt("mods", 0)).also {
                    require(it.key in 1..70 && it.mods in 0..15)
                }
            }
        } ?: emptyList()
        val text = value.optString("text", "")
        val action = value.optString("action", "")
        val prefix = if (value.optBoolean("pre", false)) listOf(BindingStep.Preset("tmux.prefix")) else emptyList()
        return when {
            key in listOf(-1, -2, -4, -8) -> listOf(BindingStep.Modifier(-key))
            key == -200 -> listOf(BindingStep.Keyboard)
            text.isNotEmpty() -> listOf(BindingStep.Text(text))
            action.isNotEmpty() -> listOf(BindingStep.Action(action).also(::validate))
            sequence.isNotEmpty() -> prefix + sequence
            key == 0 -> emptyList()
            key in -103..-101 -> listOf(BindingStep.Pointer(-100 - key))
            key == -201 -> listOf(BindingStep.Preset("tmux.previousPane"))
            else -> prefix + listOf(BindingStep.Key(key, mods)) +
                if (second > 0) listOf(BindingStep.Key(second, secondMods)) else emptyList()
        }
    }
}
