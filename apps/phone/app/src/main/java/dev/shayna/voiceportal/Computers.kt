package dev.shayna.voiceportal

import android.content.SharedPreferences
import org.json.JSONObject

/** The saved connection fields of one computer. Text fields are empty, and the input port is null, if they are not set. */
data class ComputerProfile(
    val host: String,
    val port: Int,
    val token: String,
    val serverPin: String,
    val inputHost: String = "",
    val inputPort: Int? = null,
    val inputToken: String = "",
) {
    /** The address and the pinned identity say which computer it is. Tokens and ports can change. */
    fun sameComputer(other: ComputerProfile): Boolean {
        val pin = pin(serverPin)
        return host.isNotBlank() && host.trim().equals(other.host.trim(), ignoreCase = true) && pin != null && pin == pin(other.serverPin)
    }

    private fun pin(value: String) = runCatching { PinnedTls.normalizePin(value) }.getOrNull()

    /** Without the tokens, so that they cannot end up in a log. */
    override fun toString() = "ComputerProfile($host:$port, input ${inputHost.ifEmpty { "-" }}:${inputPort ?: "-"})"
}

/**
 * The saved computers. The active one also stands in the plain connection fields, where version 14, the
 * microphone and [Remote] read it. Choosing a computer never allows its microphone: that stays off
 * until the user starts it.
 *
 * Changing the active computer needs a stopped microphone. Call [Remote.disconnect] before and
 * [Remote.connect] and [MicControl.computerChanged] after it.
 */
class Computers(private val prefs: SharedPreferences) {
    private val fields = listOf("host", "port", "token", "server_pin", "input_host", "input_port", "input_token")
    private val saved get() = runCatching { JSONObject(prefs.getString("computers_v1", null) ?: "{}") }.getOrDefault(JSONObject())
    val current get() = prefs.getString("computer_name", null) ?: prefs.getString("host", "").orEmpty()
    val names get() = saved.keys().asSequence().toList().sorted()

    fun profile(name: String): ComputerProfile? = saved.optJSONObject(name)?.let { row ->
        ComputerProfile(row.optString("host"), row.optInt("port", AUDIO_PORT), row.optString("token"), row.optString("server_pin"),
            row.optString("input_host"), if (row.has("input_port")) row.optInt("input_port") else null, row.optString("input_token"))
    }

    /** The plain fields, whether they are saved under a name or not. */
    val active: ComputerProfile
        get() = ComputerProfile(prefs.getString("host", "").orEmpty(), prefs.getInt("port", AUDIO_PORT), prefs.getString("token", "").orEmpty(),
            prefs.getString("server_pin", "").orEmpty(), prefs.getString("input_host", "").orEmpty(),
            if (prefs.contains("input_port")) prefs.getInt("input_port", 0) else null, prefs.getString("input_token", "").orEmpty())

    /** Saves the plain fields as [name] and makes that the active computer. */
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
        activate(edit, profile)
        edit.apply()
    }

    private fun activate(edit: SharedPreferences.Editor, profile: JSONObject) {
        for (key in fields) when (val value = profile.opt(key)) {
            is String -> edit.putString(key, value)
            is Int -> edit.putInt(key, value)
            else -> edit.remove(key)
        }
    }

    /**
     * Call at start. Brings the entry of the active computer up to date, or adds it if it has none.
     * If the plain fields belong to another computer than the active name, a pairing was cut off
     * before [adopt]. The fields then get their own entry, and the named one keeps its data.
     */
    fun sync() {
        val fields = active
        if (fields.host.isBlank()) return
        val entry = profile(current)
        val other = entry != null && !entry.sameComputer(fields) &&
            (!entry.host.trim().equals(fields.host.trim(), ignoreCase = true) || (entry.serverPin.isNotBlank() && fields.serverPin.isNotBlank()))
        if (other) adopt() else remember()
    }

    /**
     * Call after a pairing wrote the plain fields. A computer that is already saved is updated and
     * keeps its name. A new one is named after its address. Returns the name.
     */
    fun adopt(): String {
        val fields = active
        return (find(fields) ?: free(fields.host.trim())).also(::remember)
    }

    /** The entry for the same computer. If there are several, the active one counts. */
    private fun find(profile: ComputerProfile) = (listOf(current) + names).firstOrNull { profile(it)?.sameComputer(profile) == true }

    private fun free(name: String): String {
        val taken = names
        return if (name !in taken) name else generateSequence(2) { it + 1 }.map { "$name $it" }.first { it !in taken }
    }

    /**
     * Saves what was entered by hand. [replacing] is the entry that was being edited, or null for a new
     * one. If a new one is already saved, that entry is updated and takes the new name. False if the
     * name is empty or belongs to another entry.
     *
     * An entry that was active stays active with its new values. A new one is not selected.
     */
    fun save(name: String, profile: ComputerProfile, replacing: String? = null): Boolean {
        val wanted = name.trim()
        val old = replacing ?: find(profile)
        if (wanted.isEmpty() || profile.host.isBlank() || (wanted in names && wanted != old)) return false
        val row = JSONObject().put("host", profile.host.trim()).put("port", profile.port).put("token", profile.token)
            .put("server_pin", profile.serverPin.trim())
        if (profile.inputHost.isNotBlank()) row.put("input_host", profile.inputHost.trim())
        profile.inputPort?.let { row.put("input_port", it) }
        if (profile.inputToken.isNotBlank()) row.put("input_token", profile.inputToken)
        val list = saved
        val edit = prefs.edit()
        if (old != null && current == old) {
            // A new address, token or identity deserves a new try at the microphone.
            if (active != profile) edit.remove(StreamService.PREF_ACCESS_DENIED)
            activate(edit.putString("computer_name", wanted), row)
        }
        old?.let(list::remove)
        edit.putString("computers_v1", list.put(wanted, row).toString()).apply()
        return true
    }

    /** False if [to] is empty or taken. */
    fun rename(from: String, to: String): Boolean {
        val name = to.trim()
        val list = saved
        if (!list.has(from) || name.isEmpty() || (name != from && list.has(name))) return false
        val row = list.getJSONObject(from)
        list.remove(from)
        val edit = prefs.edit().putString("computers_v1", list.put(name, row).toString())
        if (from == current) edit.putString("computer_name", name)
        edit.apply()
        return true
    }

    /** Forgets a computer with its tokens. If it was the active one, no computer is set up afterwards. */
    fun delete(name: String) {
        val list = saved
        list.remove(name)
        val edit = prefs.edit().putString("computers_v1", list.toString())
        if (name == current) {
            fields.forEach(edit::remove)
            edit.remove("computer_name").remove(StreamService.PREF_ACCESS_DENIED).putBoolean(StreamService.PREF_VOICE_ENABLED, false)
        }
        edit.apply()
    }

    private companion object { const val AUDIO_PORT = 47225 }
}
