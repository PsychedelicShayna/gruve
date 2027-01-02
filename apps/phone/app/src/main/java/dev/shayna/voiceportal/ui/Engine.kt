package dev.shayna.voiceportal.ui

import android.content.Context
import android.content.SharedPreferences
import dev.shayna.voiceportal.BindingLibrary
import dev.shayna.voiceportal.Computers
import dev.shayna.voiceportal.DeckStore
import dev.shayna.voiceportal.MicControl
import dev.shayna.voiceportal.PadStore
import dev.shayna.voiceportal.Remote
import dev.shayna.voiceportal.UiState
import dev.shayna.voiceportal.VoiceStore

/**
 * Everything of the app that is not on the screen, put together once. It holds no view and no
 * activity, so that the activity can hand it to its successor and the connection survives that.
 */
class Engine(context: Context, val prefs: SharedPreferences = context.getSharedPreferences("settings", Context.MODE_PRIVATE)) {
    val ui = UiState(prefs)
    val computers = Computers(prefs)
    val edit = EditSession(PadStore(prefs), DeckStore(prefs), VoiceStore(prefs))
    /** The built-in tmux presets follow the prefix of the deck, also while that is being changed. */
    val library = BindingLibrary(prefs) { edit.deck.prefix }
    val remote = Remote(prefs, library)
    val mic = MicControl(context, prefs)
}
