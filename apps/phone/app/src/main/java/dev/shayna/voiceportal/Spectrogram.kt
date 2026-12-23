package dev.shayna.voiceportal

import java.util.concurrent.locks.ReentrantLock
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.floor
import kotlin.math.ln
import kotlin.math.log10
import kotlin.math.max
import kotlin.math.pow
import kotlin.math.sin

/**
 * Short-time Fourier transform of one 48 kHz mono source, one column per
 * [HOP_FRAMES] capture frames. Rows are log-spaced from [F_MIN] to [F_MAX],
 * row 0 at the top (highest frequency); each pixel's brightness is the band's
 * power in dB between [FLOOR_DB] and [CEIL_DB] relative to a full-scale sine.
 *
 * The capture thread calls [offer] and never blocks: if the drawing thread
 * holds the lock, that frame is skipped. Plain Kotlin, no Android imports, so
 * protocol-test can run it on the JVM.
 */
class Spectrogram(val rows: Int = 128) {
    companion object {
        const val RATE = 48000
        const val FFT = 2048 // 42.7 ms window, 23.4 Hz bins
        const val FRAME = 960 // one 20 ms capture frame
        const val HOP_FRAMES = 2 // a column every 40 ms: 25 columns per second
        const val COLUMNS_PER_SECOND = RATE / (FRAME * HOP_FRAMES)
        const val F_MIN = 50.0
        const val F_MAX = 20000.0
        const val FLOOR_DB = -100.0
        const val CEIL_DB = -20.0

        /** Frequency at [fraction] of the height, 0 = bottom. */
        fun frequencyAt(fraction: Double) = F_MIN * (F_MAX / F_MIN).pow(fraction)
        /** Height fraction of [hz], 0 = bottom. */
        fun fractionOf(hz: Double) = ln(hz / F_MIN) / ln(F_MAX / F_MIN)

        /** Black through purple, red and orange to pale yellow: black stays OLED black. */
        val PALETTE = IntArray(256).also { lut ->
            val stops = doubleArrayOf(0.0, 0.15, 0.35, 0.55, 0.75, 0.9, 1.0)
            val rgb = arrayOf(intArrayOf(0, 0, 0), intArrayOf(24, 12, 60), intArrayOf(104, 22, 112), intArrayOf(190, 56, 84), intArrayOf(248, 140, 20), intArrayOf(246, 218, 80), intArrayOf(252, 254, 170))
            for (i in 0 until 256) {
                val t = i / 255.0
                var s = 0
                while (s < stops.size - 2 && t > stops[s + 1]) s++
                val f = ((t - stops[s]) / (stops[s + 1] - stops[s])).coerceIn(0.0, 1.0)
                val c = IntArray(3) { (rgb[s][it] + (rgb[s + 1][it] - rgb[s][it]) * f).toInt() }
                lut[i] = (0xff shl 24) or (c[0] shl 16) or (c[1] shl 8) or c[2]
            }
        }
    }

    private val lock = ReentrantLock()
    private val ring = ShortArray(FFT)
    private var head = 0
    private var frames = 0
    private var pending = false

    private val window = DoubleArray(FFT) { 0.5 - 0.5 * cos(2 * PI * it / (FFT - 1)) }
    private val reversed = IntArray(FFT).also { r ->
        val bits = Integer.numberOfTrailingZeros(FFT)
        for (i in 0 until FFT) r[i] = Integer.reverse(i) ushr (32 - bits)
    }
    private val twiddleRe = DoubleArray(FFT / 2) { cos(-2 * PI * it / FFT) }
    private val twiddleIm = DoubleArray(FFT / 2) { sin(-2 * PI * it / FFT) }
    private val re = DoubleArray(FFT)
    private val im = DoubleArray(FFT)
    private val power = DoubleArray(FFT / 2 + 1)
    private val result = IntArray(rows)

    // Per row: a band wider than one bin takes the strongest bin in it; a
    // narrower band (low frequencies) interpolates between its two nearest bins.
    private val bandLow = IntArray(rows)
    private val bandHigh = IntArray(rows)
    private val center = DoubleArray(rows)

    init {
        val binHz = RATE.toDouble() / FFT
        for (row in 0 until rows) {
            val fromBottom = rows - 1 - row
            val lo = frequencyAt((fromBottom - 0.5) / (rows - 1)) / binHz
            val hi = frequencyAt((fromBottom + 0.5) / (rows - 1)) / binHz
            center[row] = frequencyAt(fromBottom.toDouble() / (rows - 1)) / binHz
            bandLow[row] = kotlin.math.ceil(lo).toInt().coerceIn(1, FFT / 2)
            bandHigh[row] = floor(hi).toInt().coerceIn(1, FFT / 2)
        }
    }

    /** Capture thread: one frame of [FRAME] little-endian 16-bit samples at [offset]. */
    fun offer(bytes: ByteArray, offset: Int) {
        if (!lock.tryLock()) return
        try {
            for (i in 0 until FRAME) {
                ring[head] = ((bytes[offset + i * 2].toInt() and 255) or (bytes[offset + i * 2 + 1].toInt() shl 8)).toShort()
                head = (head + 1) % FFT
            }
            if (++frames >= HOP_FRAMES) { frames = 0; pending = true }
        } finally { lock.unlock() }
    }

    /** Drawing thread: the newest column as ARGB, or null when no new audio arrived. Storage is reused. */
    fun column(): IntArray? {
        if (!lock.tryLock()) return null
        try {
            if (!pending) return null
            pending = false
            for (i in 0 until FFT) {
                val n = reversed[i]
                re[n] = ring[(head + i) % FFT] / 32768.0 * window[i]
                im[n] = 0.0
            }
        } finally { lock.unlock() }
        var size = 2
        while (size <= FFT) {
            val half = size / 2
            val step = FFT / size
            var base = 0
            while (base < FFT) {
                for (k in 0 until half) {
                    val a = base + k
                    val b = a + half
                    val wr = twiddleRe[k * step]
                    val wi = twiddleIm[k * step]
                    val tr = wr * re[b] - wi * im[b]
                    val ti = wr * im[b] + wi * re[b]
                    re[b] = re[a] - tr; im[b] = im[a] - ti
                    re[a] += tr; im[a] += ti
                }
                base += size
            }
            size *= 2
        }
        // A full-scale sine through a Hann window peaks at FFT / 4 in magnitude: that is 0 dB.
        val reference = (FFT / 4.0) * (FFT / 4.0)
        for (bin in power.indices) power[bin] = (re[bin] * re[bin] + im[bin] * im[bin]) / reference
        for (row in 0 until rows) {
            val p = if (bandHigh[row] > bandLow[row]) {
                var m = 0.0
                for (bin in bandLow[row]..bandHigh[row]) m = max(m, power[bin])
                m
            } else {
                val c = center[row].coerceIn(1.0, FFT / 2 - 1.0)
                val left = c.toInt()
                val f = c - left
                power[left] * (1 - f) + power[left + 1] * f
            }
            val db = if (p > 0) 10 * log10(p) else FLOOR_DB
            result[row] = PALETTE[(((db - FLOOR_DB) / (CEIL_DB - FLOOR_DB)).coerceIn(0.0, 1.0) * 255).toInt()]
        }
        return result
    }
}
