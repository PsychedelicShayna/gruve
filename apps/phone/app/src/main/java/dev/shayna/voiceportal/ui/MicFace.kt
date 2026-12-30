// STUB: replaced by lane faces
package dev.shayna.voiceportal.ui

import dev.shayna.voiceportal.FaceId
import dev.shayna.voiceportal.MicSnapshot

/**
 * The microphone: [Host.mic] and its snapshot, [Host.startMic], [Host.fixMic]. The PC is asked while
 * this face is visible, and once more whenever it opens.
 *
 * From the old Audio screen it also has to take over: the visualizer can be switched off
 * ("visualization"), its time span ("spectrum_seconds": 5, 10, 30, 60), which source it shows, and the
 * full report of the last check ([MicSnapshot.report]).
 */
class MicFace(private val host: Host) : Face {
    override val id = FaceId.MIC
    override val title = "Microphone"
    private val mute = KeyButton(host.context, Shape.TILE).apply { onPress = { host.mic.toggleMute() } }
    private val check = KeyButton(host.context, Shape.TILE).apply { label = "Check PC"; onPress = { host.mic.check() } }
    private val start = KeyButton(host.context, Shape.TILE).apply {
        onPress = { if (host.mic.snapshot.streaming) host.mic.stop() else host.startMic() }
        fireOnLift = true
    }
    override val primary = KeyGrid(host.context, 2, Theme.TILE_HEIGHT).apply { addView(mute); addView(check) }
    override val more = KeyGrid(host.context, 1, Theme.TILE_HEIGHT).apply { addView(start) }

    override fun refresh() = onMicChanged(host.mic.snapshot)
    override fun onMicChanged(mic: MicSnapshot) {
        mute.label = if (mic.muted) "Unmute" else "Mute"
        start.label = if (mic.streaming) "Stop streaming" else "Start mic"
        start.sub = mic.title
    }
}
