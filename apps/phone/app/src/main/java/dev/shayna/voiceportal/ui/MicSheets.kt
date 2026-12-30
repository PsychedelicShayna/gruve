package dev.shayna.voiceportal.ui

import android.content.SharedPreferences
import android.widget.LinearLayout
import android.widget.TextView
import dev.shayna.voiceportal.MicSnapshot
import dev.shayna.voiceportal.MicSource

/**
 * The last check with all its numbers, for whoever wants to look closer than the chain does. It stays
 * up to date while it is open: [MicFace] hands it every snapshot.
 */
internal class MicDetails(private val host: Host) {
    private val context = host.context
    private val title = line(size = 15f, color = Theme.INK, medium = true)
    private val detail = line()
    private val sources = LinearLayout(context).apply { orientation = LinearLayout.VERTICAL }
    private val reportTitle = SectionLabel(context, "Last check")
    private val report = line(size = Theme.TEXT_SMALL, color = Theme.INK).apply {
        typeface = Theme.MONO
        setTextIsSelectable(true)
    }
    private val sheet = Sheet(
        title = "Microphone details",
        body = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            for (part in listOf(title, detail, SectionLabel(context, "Sources"), sources, reportTitle, report)) addView(part)
        },
        footer = KeyButton(context).apply { label = "Check again"; fireOnLift = true; onPress = { host.mic.check() } },
    )

    /** Words that stand in line with the section labels. */
    private fun line(size: Float = Theme.TEXT_BODY, color: Int = Theme.MUTED, medium: Boolean = false) =
        words(context, size = size, color = color, medium = medium).apply { setPadding(px(2f), 0, px(2f), 0) }

    val isOpen get() = sheet.isOpen

    fun open() {
        update(host.mic.snapshot)
        host.openSheet(sheet)
    }

    fun update(mic: MicSnapshot) {
        title.text = mic.title
        detail.text = mic.problem?.text ?: mic.detail
        detail.setTextColor(if (mic.problem == null) Theme.MUTED else Theme.GOLD)
        showSources(mic.sources.filter { it.selected || it.running })
        val text = mic.report.ifEmpty { "No check yet." }
        // A new text would throw away what the user is just selecting to copy.
        if (report.text.toString() != text && !report.hasSelection()) report.text = text
    }

    private fun showSources(list: List<MicSource>) {
        while (sources.childCount > 2 * list.size) sources.removeViewAt(sources.childCount - 1)
        while (sources.childCount < 2 * list.size) {
            sources.addView(line(color = Theme.INK))
            sources.addView(line(size = Theme.TEXT_CHIP).apply { setPadding(px(2f), 0, px(2f), px(8f)) })
        }
        list.forEachIndexed { i, source ->
            (sources.getChildAt(2 * i) as TextView).text = "${source.name} (${source.code})"
            (sources.getChildAt(2 * i + 1) as TextView).apply {
                text = micSourceLine(source)
                setTextColor(if (source.error == null) Theme.MUTED else Theme.RED_TEXT)
            }
        }
    }
}

/** How the spectrogram is drawn: how far back it reaches, which source it shows, or not at all. */
internal fun openPictureSettings(host: Host, shown: Int?, onSource: (Int) -> Unit, onChanged: () -> Unit) {
    val context = host.context
    var source = shown
    val running = host.mic.snapshot.sources.filter { it.running }
    host.openSheet(Sheet("Spectrogram", LinearLayout(context).apply {
        orientation = LinearLayout.VERTICAL
        addView(words(context, "What the phone hears. Time runs to the right, high tones are at the top, and bright means loud. The phone always keeps the last minute.").apply { setPadding(px(2f), 0, px(2f), 0) })
        addView(SectionLabel(context, "How far back"))
        addView(MoreChoice(context, MicPicture.SPANS.map { it to "$it s" }, { MicPicture.seconds(host.prefs) }) { MicPicture.setSeconds(host.prefs, it); onChanged() }.view)
        if (running.size > 1) {
            addView(SectionLabel(context, "Which source"))
            addView(MoreChoice(context, running.map { it.id to it.name }, { source }) { source = it; onSource(it); onChanged() }.view)
        }
        addView(SectionLabel(context, "Picture"))
        addView(MoreChoice(context, listOf(true to "On", false to "Off"), { MicPicture.on(host.prefs) }) { MicPicture.setOn(host.prefs, it); onChanged() }.view)
    }))
}

/** The saved settings of the spectrogram, shared with version 14. */
internal object MicPicture {
    val SPANS = listOf(5, 10, 30, 60)

    fun on(prefs: SharedPreferences) = prefs.getBoolean("visualization", true)
    fun setOn(prefs: SharedPreferences, on: Boolean) = prefs.edit().putBoolean("visualization", on).apply()
    fun seconds(prefs: SharedPreferences) = prefs.getInt("spectrum_seconds", 10)
    fun setSeconds(prefs: SharedPreferences, seconds: Int) = prefs.edit().putInt("spectrum_seconds", seconds).apply()
}
