package dev.shayna.voiceportal

import android.content.SharedPreferences
import org.json.JSONObject

/** Keep the active fields readable by the previous APK. Never persist microphone permission per PC. */
internal class Computers(private val prefs: SharedPreferences) {
    private val fields = listOf("host", "port", "token", "server_pin", "input_host", "input_port", "input_token")
    private val saved get() = JSONObject(prefs.getString("computers_v1", "{}") ?: "{}")
    val current get() = prefs.getString("computer_name", null) ?: prefs.getString("host", "").orEmpty()
    val names get() = saved.keys().asSequence().toList().sorted()

    fun remember(name: String = current) {
        if (name.isBlank() || prefs.getString("host", "").isNullOrBlank()) return
        val profile = JSONObject()
        val values = prefs.all
        fields.forEach { key -> values[key]?.let { profile.put(key, it) } }
        prefs.edit().putString("computer_name", name)
            .putString("computers_v1", saved.put(name, profile).toString()).apply()
    }

    fun select(name: String) {
        val profile = saved.getJSONObject(name)
        val edit = prefs.edit().putString("computer_name", name)
            .putBoolean(StreamService.PREF_VOICE_ENABLED, false).remove(StreamService.PREF_ACCESS_DENIED)
        for (key in fields) when (val value = profile.opt(key)) {
            is String -> edit.putString(key, value)
            is Int -> edit.putInt(key, value)
            else -> edit.remove(key)
        }
        edit.apply()
    }
}
