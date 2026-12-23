package dev.shayna.voiceportal

import java.util.function.LongSupplier
import javax.crypto.Cipher
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

/** One single-producer, non-resumable audio key. PCM and ciphertext share a buffer. */
class SecureAudio(id: ByteArray, key: ByteArray, prefix: ByteArray, lifetimeMs: Long,
                  private val clock: LongSupplier = LongSupplier(System::nanoTime)) {
    companion object {
        const val HEADER = 32
        const val TAG = 16
        const val MAX_PCM = 1920
    }
    private val sessionId = id.copyOf()
    private val secret = SecretKeySpec(key, "AES")
    private val nonce = ByteArray(12)
    private val cipher = Cipher.getInstance("AES/GCM/NoPadding")
    private val expires = clock.asLong + (lifetimeMs - 5000) * 1_000_000
    private var counter = 0L
    private var initializedBuffer: ByteArray? = null
    init {
        require(id.size == 16 && key.size == 32 && prefix.size == 8)
        require(lifetimeMs in 10_000..600_000)
        prefix.copyInto(nonce)
    }
    internal fun remainingMs() = ((expires - clock.asLong) / 1_000_000).coerceAtLeast(0)

    fun seal(packet: ByteArray, pcmBytes: Int): Int {
        check(clock.asLong < expires) { "Encrypted audio key expired; restart streaming" }
        check(counter < 0x1_0000_0000L) { "Encrypted audio sequence exhausted" }
        require(pcmBytes in 2..MAX_PCM && pcmBytes % 2 == 0 && packet.size == HEADER + pcmBytes + TAG)
        if (initializedBuffer !== packet) {
            packet[0] = 'V'.code.toByte(); packet[1] = 'P'.code.toByte()
            packet[2] = 'R'.code.toByte(); packet[3] = 'T'.code.toByte()
            packet[4] = 2; packet[5] = 1; packet[6] = 0; packet[7] = 0
            packet[8] = 0; packet[9] = 0; packet[10] = 0xbb.toByte(); packet[11] = 0x80.toByte()
            sessionId.copyInto(packet, 16)
            initializedBuffer = packet
        }
        val sequence = counter.toInt()
        for (i in 0..3) {
            val b = (sequence ushr (24 - i * 8)).toByte()
            packet[12 + i] = b
            nonce[8 + i] = b
        }
        // JCA requires a fresh parameter object per nonce; reuse the Cipher, key,
        // nonce, header and packet, and use its caller-supplied output API.
        cipher.init(Cipher.ENCRYPT_MODE, secret, GCMParameterSpec(128, nonce))
        cipher.updateAAD(packet, 0, HEADER)
        val n = cipher.doFinal(packet, HEADER, pcmBytes, packet, HEADER)
        check(n == pcmBytes + TAG)
        counter++
        return sequence
    }
}
