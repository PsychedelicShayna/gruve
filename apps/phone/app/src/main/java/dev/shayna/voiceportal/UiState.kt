package dev.shayna.voiceportal

import android.content.SharedPreferences

enum class FaceId { KEYS, VOICE, MIC, MORE }
enum class Detent { CLOSED, PEEK, OPEN }
/** How the left button is held: by resting on the pad, or by a tap and then a second touch. */
enum class TapMode { HOLD, TAPDRAG }
enum class StripSide { RIGHT, LEFT, OFF }

/** Where the screen was left, and how the pointer is set up. An unknown saved value counts as the default. */
class UiState(private val prefs: SharedPreferences) {
    var face: FaceId
        get() = read("ui_face", FaceId.KEYS)
        set(value) = write("ui_face", value)
    /** A new install shows the trackpad with one row of keys. */
    var detent: Detent
        get() = read("ui_detent", Detent.PEEK)
        set(value) = write("ui_detent", value)
    /** Page of the Keys face. It can point behind the last page after pages were deleted elsewhere. */
    var page: Int
        get() = prefs.getInt("ui_page", 0).coerceAtLeast(0)
        set(value) = prefs.edit().putInt("ui_page", value).apply()
    var tapMode: TapMode
        get() = read("pointer_tap_mode", TapMode.HOLD)
        set(value) = write("pointer_tap_mode", value)
    /** The page follows the fingers, as on a phone. */
    var naturalScroll: Boolean
        get() = prefs.getBoolean("scroll_natural", true)
        set(value) = prefs.edit().putBoolean("scroll_natural", value).apply()
    var stripSide: StripSide
        get() = read("strip_side", StripSide.RIGHT)
        set(value) = write("strip_side", value)
    /** Pointer speed, shared with version 14. [Remote.move] applies it. */
    var speed: Float
        get() = prefs.getFloat("sensitivity", 1f)
        set(value) = prefs.edit().putFloat("sensitivity", value.coerceIn(.25f, 4f)).apply()

    private inline fun <reified T : Enum<T>> read(key: String, default: T): T =
        prefs.getString(key, null)?.let { saved -> enumValues<T>().firstOrNull { it.name.equals(saved, ignoreCase = true) } } ?: default
    private fun write(key: String, value: Enum<*>) = prefs.edit().putString(key, value.name.lowercase()).apply()
}
