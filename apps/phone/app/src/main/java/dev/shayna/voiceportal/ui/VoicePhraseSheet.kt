package dev.shayna.voiceportal.ui

import android.widget.LinearLayout
import dev.shayna.voiceportal.Phrase

/** Asks for a phrase of [EditSession.voice] and puts it there. [index] null is for a new one at the end. */
internal fun editPhrase(host: Host, index: Int?) {
    val before = index?.let { host.edit.voice.phrases.getOrNull(it) ?: return }
    val text = Field(host.context, "What you say").apply { this.text = before?.text.orEmpty() }
    val meaning = Field(host.context, "What it does, if you want to be reminded").apply { this.text = before?.meaning.orEmpty() }
    lateinit var sheet: Sheet

    fun put(phrase: Phrase?) {
        val voice = host.edit.voice
        val phrases = voice.phrases.toMutableList()
        when {
            index == null -> phrases.add(phrase ?: return sheet.close())
            phrases.getOrNull(index) != before -> { host.toast("The phrases changed in the meantime. Nothing was saved."); return sheet.close() }
            phrase == null -> phrases.removeAt(index)
            else -> phrases[index] = phrase
        }
        host.edit.changeVoice(voice.copy(phrases = phrases))
        sheet.close()
    }

    val buttons = KeyGrid(host.context, if (before == null) 1 else 2).apply {
        if (before != null) addView(KeyButton(context).apply { label = "Delete"; look = Look.DANGER; fireOnLift = true; onPress = { put(null) } })
        addView(KeyButton(context).apply {
            label = "Save"; look = Look.PRIMARY; fireOnLift = true
            onPress = {
                val said = text.text.trim()
                if (said.isEmpty()) text.complain("Enter what to say.") else put(Phrase(said, meaning.text.trim()))
            }
        })
    }
    sheet = Sheet(
        title = if (before == null) "New phrase" else "Phrase",
        body = LinearLayout(host.context).apply {
            orientation = LinearLayout.VERTICAL
            addView(text); addView(meaning)
            addView(words(context, "A reminder for you. The microphone carries what you say, and the computer decides what it means.", Theme.TEXT_SMALL)
                .apply { setPadding(px(2f), px(10f), px(2f), 0) })
        },
        footer = buttons,
    )
    host.openSheet(sheet)
}
