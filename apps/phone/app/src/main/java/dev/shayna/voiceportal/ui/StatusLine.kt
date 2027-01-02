package dev.shayna.voiceportal.ui

import android.annotation.SuppressLint
import android.graphics.Canvas
import android.graphics.Paint
import android.text.TextPaint
import android.view.View
import dev.shayna.voiceportal.Detent
import dev.shayna.voiceportal.FaceId
import dev.shayna.voiceportal.Link
import dev.shayna.voiceportal.LinkState
import dev.shayna.voiceportal.MicSnapshot
import dev.shayna.voiceportal.MicState

/**
 * The top line: which computer the phone is linked to on the left, and what the microphone does on the
 * right. It only shows. A tap opens the Mic face, which explains both.
 */
@SuppressLint("ViewConstructor")
class StatusLine(private val host: Host) : View(host.context) {
    private var link: LinkState = host.remote.state
    private var mic: MicSnapshot = host.mic.snapshot
    private val light = Paint(Paint.ANTI_ALIAS_FLAG)
    private val strong = Theme.textPaint(context, SIZE, Theme.INK, Theme.MEDIUM)
    private val plain = Theme.textPaint(context, SIZE, Theme.MUTED)

    init {
        setBackgroundColor(Theme.SHELL)
        accessibilityLiveRegion = ACCESSIBILITY_LIVE_REGION_NONE
        setOnClickListener { host.showFace(FaceId.MIC, Detent.OPEN) }
        refresh()
    }

    fun refresh() {
        link = host.remote.state; mic = host.mic.snapshot
        contentDescription = "${link.computer} ${link.text}. ${mic.line}. Open the microphone."
        invalidate()
    }

    override fun onDraw(canvas: Canvas) {
        val y = height / 2f
        val side = dp(14f); val gap = dp(6f); val radius = dp(3.5f)

        // The right side is short and keeps its place. An error on the left can be long and is cut.
        val sound = plain.cut(mic.line, width / 2f)
        val soundLeft = width - side - plain.measureText(sound)
        plain.color = if (mic.state == MicState.LIVE) Theme.MUTED else micLight(mic)
        canvas.drawMiddle(sound, soundLeft, y, plain)
        light.color = micLight(mic)
        canvas.drawCircle(soundLeft - gap - radius, y, radius, light)

        val linked = link.link == Link.LINKED
        light.color = when (link.link) { Link.LINKED -> Theme.MINT; Link.NOT_SET_UP -> Theme.UNLIT; else -> Theme.GOLD }
        canvas.drawCircle(side + radius, y, radius, light)
        val nameLeft = side + 2 * radius + gap
        val room = soundLeft - 2 * gap - 2 * radius - dp(10f) - nameLeft
        val name = strong.cut(link.computer.ifEmpty { "No computer" }, room * if (linked) .8f else .5f)
        canvas.drawMiddle(name, nameLeft, y, strong)
        plain.color = if (linked || link.link == Link.NOT_SET_UP) Theme.MUTED else Theme.GOLD
        val used = strong.measureText(name)
        canvas.drawMiddle(cut(plain, " · ${link.text}", room - used), nameLeft + used, y, plain)
    }

    private fun cut(paint: TextPaint, text: String, room: Float) = if (room < dp(20f)) "" else paint.cut(text, room)

    private companion object { const val SIZE = Theme.TEXT_SMALL }
}

/** The colour of the microphone's light, here, on its tab and on its face. */
fun micLight(mic: MicSnapshot): Int = when (mic.state) {
    MicState.LIVE -> if (mic.problem == null) Theme.MINT else Theme.GOLD
    MicState.MUTED, MicState.STARTING -> Theme.GOLD
    MicState.OFF, MicState.FAILED -> Theme.RED
}
