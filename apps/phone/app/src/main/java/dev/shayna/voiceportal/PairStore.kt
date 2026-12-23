package dev.shayna.voiceportal

import android.content.SharedPreferences
import java.security.MessageDigest

private val phoneToken = Regex("vp1_[A-Za-z0-9_-]{28}")

// Only the PC verifies access. This shape opts new profiles into phone-side status checks.
internal fun isPhoneToken(token: String) = phoneToken.matches(token)

/** Public display label only. Never use this to authenticate or infer a grant of access. */
internal fun pairedPhoneId(token: String): String? {
    if (!isPhoneToken(token)) return null
    val domain = "voiceportal-phone-id-v1:"
    val id = MessageDigest.getInstance("SHA-256").digest((domain + token).toByteArray(Charsets.US_ASCII))
    return id.take(8).joinToString("") { "%02x".format(it) }
}

// Earlier builds already store the same issued token. Avoid a separate ID preference
// that would be absent after upgrades or stale after manual edits.
internal fun SharedPreferences.savedPhoneId() = pairedPhoneId(getString("token", "").orEmpty())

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
        .remove(StreamService.PREF_ACCESS_DENIED)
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
        "input_host", "input_port", "input_token", "source_choice", StreamService.PREF_ACCESS_DENIED)) {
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
