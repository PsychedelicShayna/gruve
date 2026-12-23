package dev.shayna.voiceportal

import android.content.SharedPreferences
import android.graphics.RectF
import org.json.JSONArray
import org.json.JSONObject
import kotlin.math.abs

/** Geometry is relative to the entire pad, independent of orientation and IME height. */
data class PadButton(
    val id: Long,
    val x: Float,
    val y: Float,
    val width: Float,
    val height: Float,
    val slot: Slot,
) {
    fun bounds(padWidth: Int, padHeight: Int): RectF =
        RectF(x * padWidth, y * padHeight, (x + width) * padWidth, (y + height) * padHeight)
}

object PadButtonLayout {
    const val PREF_KEY = "pad_buttons_v1"

    /** Pass the user's existing five bindings, not hard-coded replacements. */
    fun defaults(slots: List<Slot>): List<PadButton> {
        val buttons = slots.mapIndexed { i, slot ->
            when {
                i < 4 -> PadButton(i + 1L, .025f, .055f + i * .175f, .19f, .15f, slot)
                i == 4 -> PadButton(i + 1L, .76f, .04f, .215f, .16f, slot)
                else -> PadButton(i + 1L, .27f + ((i - 5) % 3) * .22f,
                    .06f + ((i - 5) / 3 % 4) * .18f, .20f, .15f, slot)
            }
        }.toMutableList()
        buttons += PadButton(slots.size + 1L, .26f, .85f, .32f, .125f, Slot("Space", listOf(BindingStep.Key(60))))
        // Stop before the portrait scroll strip; zones intentionally win touches they overlap.
        buttons += PadButton(slots.size + 2L, .61f, .85f, .26f, .125f, Slot("Keyboard", listOf(BindingStep.Keyboard)))
        return buttons
    }

    fun load(preferences: SharedPreferences, defaults: List<PadButton>): List<PadButton> {
        val raw = preferences.getString(PREF_KEY, null) ?: return defaults
        // A malformed saved layout must not silently overwrite the stored bindings.
        return try {
            decode(raw).map { button ->
                // Only the untouched old default covered the scroll strip; moved or resized buttons are user choices.
                if (button.slot.steps == listOf(BindingStep.Keyboard) && abs(button.x - .62f) < 1e-4f &&
                    abs(button.y - .85f) < 1e-4f && abs(button.width - .35f) < 1e-4f && abs(button.height - .125f) < 1e-4f)
                    button.copy(x = .61f, width = .26f) else button
            }
        } catch (_: Exception) { defaults }
    }

    fun save(preferences: SharedPreferences, buttons: List<PadButton>) {
        preferences.edit().putString(PREF_KEY, encode(buttons)).apply()
    }

    fun encode(buttons: List<PadButton>): String {
        val array = JSONArray()
        buttons.forEach { button ->
            array.put(JSONObject().put("id", button.id).put("x", button.x)
                .put("y", button.y).put("width", button.width).put("height", button.height)
                .put("slot", SlotCodec.encode(button.slot)))
        }
        return array.toString()
    }

    fun decode(raw: String): List<PadButton> {
        val array = JSONArray(raw)
        val ids = HashSet<Long>()
        return List(array.length()) { i ->
            val value = array.getJSONObject(i)
            val id = value.getLong("id")
            val x = value.getDouble("x").toFloat()
            val y = value.getDouble("y").toFloat()
            val width = value.getDouble("width").toFloat()
            val height = value.getDouble("height").toFloat()
            require(ids.add(id) && id > 0)
            require(x.isFinite() && y.isFinite() && width.isFinite() && height.isFinite())
            require(x >= 0 && x < 1 && y >= 0 && y < 1 && width > 0 && height > 0 &&
                x + width <= 1.00001f && y + height <= 1.00001f)
            PadButton(id, x, y, width.coerceAtMost(1f - x), height.coerceAtMost(1f - y),
                SlotCodec.decode(value.getJSONObject("slot")))
        }
    }
}
