package dev.shayna.voiceportal

import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetAddress
import java.net.InetSocketAddress
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicLong

/**
 * Captures one audio source and sends one AES-GCM sealed datagram per 20 ms
 * frame, keyed by a session leased over pinned TLS ([AudioKeys]).
 * Wire layout mirrors audio_crypto.go in the daemon; keep them in sync.
 */
class Streamer(
    val host: String,
    port: Int,
    val token: String,
    val pin: String,
    private val audioSource: Int,
    /** Display name of [audioSource], from [SOURCES]. */
    val label: String,
) {
    companion object {
        const val RATE = 48000
        const val CHANNELS = 1
        const val FRAME_SAMPLES = RATE / 50 // 20 ms
        const val HEADER_LEN = SecureAudio.HEADER

        /** Capture sources offered in the UI, in display order. */
        val SOURCES = listOf(
            "Bottom mic, raw (MIC)" to MediaRecorder.AudioSource.MIC,
            "Bottom mic, voice processed (VOICE_COMMUNICATION)" to MediaRecorder.AudioSource.VOICE_COMMUNICATION,
            "Top/ear mic (CAMCORDER)" to MediaRecorder.AudioSource.CAMCORDER,
            "Speech tuned (VOICE_RECOGNITION)" to MediaRecorder.AudioSource.VOICE_RECOGNITION,
            "Unprocessed (UNPROCESSED)" to MediaRecorder.AudioSource.UNPROCESSED,
        )

        /**
         * PC source each port feeds, as install.sh and install-multisource.sh name them:
         * the base port is "voiceportal", base + i is "voiceportal-<suffix of SOURCES[i]>".
         * Only the expected name; a health reply carries the PC's actual one.
         */
        fun pcSourceName(portOffset: Int): String = if (portOffset == 0) "voiceportal" else
            "voiceportal-" + listOf("", "voice-communication", "camcorder", "voice-recognition", "unprocessed")[portOffset]

        /** The enum-style short name of [SOURCES][i], e.g. "MIC". */
        fun shortName(i: Int) = SOURCES[i].first.substringAfterLast('(').removeSuffix(")")
    }

    /** Observable counters for the UI; written by the capture thread. */
    val framesSent = AtomicLong()
    val bytesSent = AtomicLong()
    val peakLevel = AtomicInteger() // 0..32767, last frame
    @Volatile var error: String? = null
        private set
    /** Local UDP port and last sent sequence, for the health check's packet attribution. */
    @Volatile var udpPort = 0
        private set
    @Volatile var lastSequence: Int? = null
        private set
    internal val history = SpectrumHistory()
    val sourceId = SOURCES.indexOfFirst { it.second == audioSource }
    @Volatile var port = port
        private set
    @Volatile var muted = false
    @Volatile var packetsPerSecond = 0
        private set
    val uploadKB get() = packetsPerSecond * (HEADER_LEN + FRAME_SAMPLES * 2 + SecureAudio.TAG) / 1000.0

    internal val access = CaptureAccess(android.os.SystemClock.elapsedRealtime(), isPhoneToken(token))
    @Volatile private var keys = AudioKeys(host, port, token, pin)

    @Volatile private var running = false
    private var thread: Thread? = null

    /** Short enum-style name taken from the label's parentheses, e.g. "MIC". */
    val name: String get() = label.substringAfterLast('(').removeSuffix(")")

    private data class Route(val port: Int, val keys: AudioKeys)
    @Volatile private var pending: Route? = null
    @Volatile private var desiredPort = port

    @Synchronized fun routeTo(destination: Int) {
        if (desiredPort == destination) return
        desiredPort = destination
        pending?.keys?.close()
        pending = null
        if (port == destination) return
        Thread({
            val next = AudioKeys(host, destination, token, pin)
            try {
                next.start()
                synchronized(this) {
                    if (running && desiredPort == destination) pending = Route(destination, next)
                    else next.close()
                }
            } catch (e: Exception) {
                next.close()
                if (running && desiredPort == destination) error = "PC input switch failed"
            }
        }, "gruve-route").start()
    }

    fun start() {
        if (running) return
        running = true
        history.start()
        thread = Thread(::loop, "voiceportal-capture").also { it.start() }
    }

    fun stop() {
        running = false
        keys.close()
        pending?.keys?.close()
        history.stop()
        thread?.join(2000)
        thread = null
    }

    private fun loop() {
        var record: AudioRecord? = null
        var socket: DatagramSocket? = null
        try {
            val addr = InetSocketAddress(InetAddress.getByName(host), port)
            keys.start()
            if (!running) return
            val minBuf = AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
            val frameBytes = FRAME_SAMPLES * 2 * CHANNELS
            record = AudioRecord(audioSource, RATE, AudioFormat.CHANNEL_IN_MONO,
                AudioFormat.ENCODING_PCM_16BIT, maxOf(minBuf, frameBytes * 4))
            check(record.state == AudioRecord.STATE_INITIALIZED) { "AudioRecord failed for source $audioSource" }
            val packet = ByteArray(HEADER_LEN + frameBytes + SecureAudio.TAG)
            val samples = ByteBuffer.wrap(packet).order(ByteOrder.LITTLE_ENDIAN)
            val datagram = DatagramPacket(packet, packet.size, addr)
            socket = DatagramSocket()
            udpPort = socket.localPort
            record.startRecording()
            var since = android.os.SystemClock.elapsedRealtime()
            var count = 0
            while (running) {
                var filled = 0
                while (filled < frameBytes && running) {
                    val n = record.read(packet, HEADER_LEN + filled, frameBytes - filled, AudioRecord.READ_BLOCKING)
                    check(n >= 0) { "AudioRecord.read: $n" }
                    filled += n
                }
                if (!running || filled < frameBytes) break

                // PCM must be observed before in-place encryption.
                if (muted) packet.fill(0, HEADER_LEN, HEADER_LEN + frameBytes)
                history.analysis.offer(packet, HEADER_LEN)
                synchronized(this) {
                    pending?.let {
                        keys.close()
                        keys = it.keys
                        port = it.port
                        datagram.port = port
                        pending = null
                    }
                }
                var peak = 0
                for (i in 0 until FRAME_SAMPLES) {
                    val v = Math.abs(samples.getShort(HEADER_LEN + i * 2).toInt())
                    if (v > peak) peak = v
                }
                peakLevel.set(peak)

                val session = keys.current ?: error(keys.failure ?: "Encrypted audio stopped")
                val sequence = session.seal(packet, frameBytes)
                socket.send(datagram)
                count++
                val now = android.os.SystemClock.elapsedRealtime()
                if (now - since >= 1000) {
                    packetsPerSecond = (count * 1000L / (now - since)).toInt()
                    count = 0
                    since = now
                }
                framesSent.incrementAndGet()
                bytesSent.addAndGet(frameBytes.toLong())
                lastSequence = sequence
            }
        } catch (e: Exception) {
            if (running) error = "capture / encrypted transport: ${e.message}"
        } finally {
            running = false
            history.stop()
            pending?.keys?.close()
            keys.close()
            try { record?.stop() } catch (_: IllegalStateException) {}
            record?.release()
            socket?.close()
            running = false
        }
    }
}
