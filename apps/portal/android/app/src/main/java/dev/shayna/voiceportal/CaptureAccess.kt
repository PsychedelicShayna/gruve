package dev.shayna.voiceportal

/** Owned by a single capture on the main thread. A new capture gets its own state. */
internal class CaptureAccess(startedAt: Long, private val individual: Boolean) {
    private var next = startedAt + INTERVAL
    private var pending = false
    var denied = false
        private set

    fun observe(status: Int?, now: Long) {
        // Only a fully received auth rejection from the pinned peer is conclusive.
        // Disabled health, busy receivers, network loss and TLS errors are not denials.
        if (individual && status == 2) denied = true
        if (status != null) next = now + INTERVAL
    }

    fun beginProbe(now: Long): Boolean {
        if (!individual || denied || pending || now < next) return false
        pending = true
        next = now + INTERVAL
        return true
    }

    fun endProbe(status: Int?, now: Long) {
        pending = false
        observe(status, now)
    }

    private companion object {
        const val INTERVAL = 10_000L
    }
}
