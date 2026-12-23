package dev.shayna.voiceportal

/** Read a disposable grant from the test pipe. Output contains synthetic packets only. */
fun main() {
    val audio = SecureAudio(decodeHex(readln(), 16), decodeHex(readln(), 32), decodeHex(readln(), 8), readln().toLong())
    repeat(4) { seq ->
        val size = intArrayOf(2, 960, 1920, 480)[seq]
        val packet = ByteArray(SecureAudio.HEADER + size + SecureAudio.TAG)
        repeat(size) { packet[SecureAudio.HEADER + it] = (seq * 19 + it).toByte() }
        check(audio.seal(packet, size) == seq)
        System.out.write(packet)
    }
    System.out.flush()
}
