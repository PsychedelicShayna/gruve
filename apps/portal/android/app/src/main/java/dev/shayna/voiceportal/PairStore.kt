package dev.shayna.voiceportal

import android.content.SharedPreferences

/** Commit before sending VPA1. Pairing never authorizes recording. */
internal fun savePair(prefs: SharedPreferences, profile: PairProfile): Boolean {
    if (StreamService.streamers.isNotEmpty()) return false
    val old = prefs.all
    val edit = prefs.edit()
        .putString("host", profile.host)
        .putInt("port", profile.port)
        .putString("server_pin", profile.pin)
        .putString("token", profile.token)
        .putBoolean(StreamService.PREF_VOICE_ENABLED, false)
    if (profile.inputPort != null && profile.inputToken != null) {
        edit.putString("input_host", profile.host)
            .putInt("input_port", profile.inputPort)
            .putString("input_token", profile.inputToken)
    } else {
        edit.remove("input_host").remove("input_port").remove("input_token")
    }
    // All sources use consecutive ports. Keep a valid existing choice if possible.
    if (profile.port > 65536 - Streamer.SOURCES.size && prefs.getInt("source_choice", 0) == 0)
        edit.putInt("source_choice", 1)
    if (edit.commit()) return true

    // SharedPreferences updates its in-memory map even when the disk write fails.
    val rollback = prefs.edit()
    for (key in listOf("host", "port", "server_pin", "token", StreamService.PREF_VOICE_ENABLED,
        "input_host", "input_port", "input_token", "source_choice")) {
        when (val value = old[key]) {
            is String -> rollback.putString(key, value)
            is Int -> rollback.putInt(key, value)
            is Boolean -> rollback.putBoolean(key, value)
            else -> rollback.remove(key)
        }
    }
    rollback.commit()
    return false
}
