package dev.shayna.voiceportal.ui

import android.annotation.SuppressLint
import android.graphics.Canvas
import android.graphics.Paint
import android.view.View
import android.view.accessibility.AccessibilityNodeInfo
import android.widget.LinearLayout
import dev.shayna.voiceportal.Detent
import dev.shayna.voiceportal.FaceId
import dev.shayna.voiceportal.MicFix
import dev.shayna.voiceportal.MicProblem
import dev.shayna.voiceportal.MicSnapshot
import dev.shayna.voiceportal.MicSource
import dev.shayna.voiceportal.MicState
import dev.shayna.voiceportal.SourceChange
import dev.shayna.voiceportal.SpectrogramView
import dev.shayna.voiceportal.Streamer
import kotlin.math.sqrt

/**
 * The microphone. The bottom row silences it and asks the PC. Above it, from the top: what is wrong, if
 * anything is, and what helps; what the phone hears; how far that gets; which sources are sent; and
 * start or stop. Stopping needs a hold and lies apart from everything else.
 *
 * All of it comes from [dev.shayna.voiceportal.MicControl.snapshot]. MainActivity tells MicControl to
 * keep asking the PC while this face is on the screen.
 */
class MicFace(private val host: Host) : Face {
    override val id = FaceId.MIC
    override val title = "Microphone"

    private val mute = KeyButton(host.context, Shape.TILE).apply { onPress = { host.mic.toggleMute() } }
    private val check = KeyButton(host.context, Shape.TILE).apply { onPress = ::checkNow }
    override val primary: View = KeyGrid(host.context, 2, Theme.TILE_HEIGHT).apply { addView(mute); addView(check) }

    private val problem = MicProblemPanel(host)
    private val spectrogram = SpectrogramView(host.context).apply { setOnClickListener { choosePicture() } }
    private val details = MicDetails(host)
    private val chain = MicChainView(host.context, details::open)
    private val sources = KeyGrid(host.context, Streamer.SOURCES.size)
    private val start = KeyButton(host.context, Shape.TILE).apply { fireOnLift = true }

    override val more: View = LinearLayout(host.context).apply {
        orientation = LinearLayout.VERTICAL
        clipChildren = false; clipToPadding = false
        fun part(view: View, height: Int = LinearLayout.LayoutParams.WRAP_CONTENT, above: Float = 0f) =
            addView(view, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, height).apply { topMargin = px(above) })
        part(problem)
        (problem.layoutParams as LinearLayout.LayoutParams).bottomMargin = px(8f)
        part(spectrogram, px(PICTURE_HEIGHT))
        part(chain, above = 2f)
        part(SectionLabel(context, "Sources · switch them at any time"))
        part(sources)
        part(start, px(Theme.TILE_HEIGHT), above = 14f)
    }

    private var visible = false
    /** The user tapped Check PC and waits for what it says. */
    private var asked = false
    /** [MicSource.id] of the source in the picture. */
    private var pictured: Int? = null

    override fun refresh() = onMicChanged(host.mic.snapshot)

    override fun onMicChanged(mic: MicSnapshot) {
        if (asked && !mic.checking) answer(mic)
        mute.look(micMuteKey(mic))
        check.look(micCheckKey(mic, asked))
        problem.show(mic)
        showPicture(mic)
        chain.show(mic)
        showSources(mic.sources)
        showStart(mic)
        if (details.isOpen) details.update(mic)
    }

    override fun onShown() {
        visible = true
        // MainActivity asks when the deck shows the first face with answers, but not on the way from Voice to here.
        if (host.detent != Detent.CLOSED && !host.mic.snapshot.checking) host.mic.check()
        refresh()
    }

    override fun onHidden() {
        visible = false
        asked = false
        spectrogram.watch(null)
    }

    private fun KeyButton.look(key: MicKey) { label = key.label; sub = key.sub; look = key.look }

    // ----------------------------------------------------------------- check

    private fun checkNow() {
        asked = true
        host.mic.check()
        // There may be nothing to ask, and then no answer comes that would say so.
        refresh()
    }

    private fun answer(mic: MicSnapshot) {
        asked = false
        host.toast(mic.problem?.text ?: "${mic.title}. ${mic.detail}")
    }

    // --------------------------------------------------------------- picture

    private fun showPicture(mic: MicSnapshot) {
        val on = MicPicture.on(host.prefs)
        val streamers = host.mic.streamers
        val streamer = streamers.firstOrNull { it.sourceId == pictured } ?: streamers.firstOrNull()
        spectrogram.seconds = MicPicture.seconds(host.prefs)
        spectrogram.watch(streamer.takeIf { on && visible })
        spectrogram.caption = when {
            !on || streamer == null -> ""
            else -> "${mic.sources.firstOrNull { it.id == streamer.sourceId }?.name ?: streamer.name} · last ${spectrogram.seconds} s ›"
        }
        spectrogram.message = when {
            !on -> "Picture off"
            streamer == null -> "No picture while the mic is off"
            mic.muted -> "Muted"
            else -> ""
        }
        spectrogram.contentDescription = "Spectrogram. ${spectrogram.caption.ifEmpty { spectrogram.message }}. Opens its settings"
    }

    private fun choosePicture() = openPictureSettings(host,
        shown = host.mic.streamers.map { it.sourceId }.let { running -> pictured?.takeIf { it in running } ?: running.firstOrNull() },
        onSource = { pictured = it }, onChanged = ::refresh)

    // --------------------------------------------------------------- sources

    private fun showSources(list: List<MicSource>) {
        while (sources.childCount < list.size) sources.addView(MicSourceKey(host))
        list.forEachIndexed { i, source ->
            (sources.getChildAt(i) as MicSourceKey).apply {
                look(micSourceKey(source))
                show(source)
                onPress = { switch(source.id) }
            }
        }
    }

    private fun switch(id: Int) {
        val on = host.mic.snapshot.sources[id].selected
        when (host.mic.setSource(id, !on)) {
            SourceChange.OK -> Unit
            SourceChange.LAST_ONE -> host.toast("One source has to stay on. Mute the microphone if nothing should be heard.")
            SourceChange.NO_PORT -> host.toast("Each further source needs a port above the first one, and those end at 65535. Use a lower audio port.")
        }
    }

    // --------------------------------------------------------- start and stop

    private fun showStart(mic: MicSnapshot) {
        if (mic.streaming) {
            start.look(MicKey("Stop streaming", "hold to stop", Look.DANGER))
            start.holdMs = STOP_MS
            start.showsHold = true
            start.onPress = { host.toast("Hold it until it is full. A tap does not stop the microphone.") }
            start.onHold = { host.mic.stop(); host.toast("The microphone is off. Nothing is sent.") }
        } else {
            start.look(MicKey("Start mic", if (mic.computer.isEmpty()) "no computer yet" else "sends to ${mic.computer}", Look.PRIMARY))
            start.showsHold = false
            start.onPress = host::startMic
            start.onHold = null
        }
    }

    private companion object {
        const val PICTURE_HEIGHT = 64f
        const val STOP_MS = 800L
    }
}

/** What is wrong, in a sentence, with the one thing that helps. Takes no room while all is well. */
@SuppressLint("ViewConstructor")
private class MicProblemPanel(private val host: Host) : LinearLayout(host.context) {
    private val text = words(context, size = Theme.TEXT_BODY, color = Theme.INK)
    private val fix = KeyButton(context).apply { fireOnLift = true }
    private var shown: MicProblem? = null
    private var shownBad = false

    init {
        orientation = VERTICAL
        visibility = GONE
        setPadding(px(12f), px(10f), px(12f), px(12f))
        accessibilityLiveRegion = ACCESSIBILITY_LIVE_REGION_POLITE
        addView(text)
        addView(fix, LayoutParams(LayoutParams.MATCH_PARENT, px(Theme.KEY_HEIGHT)).apply { topMargin = px(8f) })
    }

    fun show(mic: MicSnapshot) {
        val problem = mic.problem
        val bad = mic.state == MicState.FAILED
        if (problem != shown || bad != shownBad) {
            shown = problem; shownBad = bad
            visibility = if (problem == null) GONE else VISIBLE
            text.text = problem?.text
            background = Theme.surface(context, if (bad) Theme.RED_FILL else Theme.GOLD_FILL, if (bad) Theme.RED_LINE else Theme.GOLD_LINE)
        }
        if (problem == null) return
        // Choosing sources is what this face is for. What helps here is to take away the ones that do not work.
        val broken = mic.sources.filter { it.selected && it.error != null }
        if (problem.fix == MicFix.SOURCES && broken.isNotEmpty()) {
            fix.label = if (broken.size == 1) "Turn it off" else "Turn them off"
            fix.onPress = { broken.forEach { host.mic.setSource(it.id, false) } }
        } else {
            fix.label = problem.fix.label
            fix.onPress = { host.fixMic(problem.fix) }
        }
    }
}

/** A source that can be on or off, with how loud it is along its lower edge. */
@SuppressLint("ViewConstructor")
private class MicSourceKey(host: Host) : KeyButton(host.context) {
    private var on = false
    private var level = 0f
    private val bar = Paint(Paint.ANTI_ALIAS_FLAG).apply { strokeWidth = dp(2f); strokeCap = Paint.Cap.ROUND; color = Theme.MINT }

    init { fireOnLift = true; textSize = Theme.TEXT_BODY }

    fun show(source: MicSource) {
        on = source.selected
        spoken = source.name
        // Loudness is felt in steps of ten times. The root is close enough and needs no floor.
        val next = if (source.running) sqrt(source.peak) else 0f
        if (next != level) { level = next; invalidate() }
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        if (level <= 0f) return
        val left = dp(9f)
        canvas.drawLine(left, height - dp(5f), left + (width - 2 * left) * level, height - dp(5f), bar)
    }

    override fun onInitializeAccessibilityNodeInfo(info: AccessibilityNodeInfo) {
        super.onInitializeAccessibilityNodeInfo(info)
        info.isCheckable = true; info.isChecked = on
    }
}
