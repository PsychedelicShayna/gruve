package dev.shayna.sensorportal

import java.io.BufferedOutputStream
import java.io.IOException
import java.net.InetSocketAddress
import java.net.Socket
import java.util.concurrent.LinkedBlockingDeque
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicLong

/**
 * Ships newline-delimited lines over TCP to host:port, reconnecting forever.
 * While disconnected, lines accumulate in memory and anything older than
 * [BUFFER_NS] is dropped (oldest first).
 */
class Sender(private val host: String, private val port: Int) {
    companion object {
        const val BUFFER_NS = 60_000_000_000L
        private const val MAX_BATCH = 4096
    }

    private class Entry(val enqueuedNs: Long, val bytes: ByteArray)

    private val queue = LinkedBlockingDeque<Entry>()
    private var thread: Thread? = null

    @Volatile private var running = false
    @Volatile var connected = false
        private set
    @Volatile var lastError: String? = null
        private set
    @Volatile var connects = 0
        private set
    val sent = AtomicLong()
    val dropped = AtomicLong()

    val queued: Int get() = queue.size

    fun start() {
        running = true
        thread = Thread(::loop, "sender").also { it.isDaemon = true; it.start() }
    }

    fun stop() {
        running = false
        thread?.interrupt()
    }

    /** [line] must already end with '\n'. */
    fun add(line: ByteArray) {
        val now = System.nanoTime()
        queue.addLast(Entry(now, line))
        val cutoff = now - BUFFER_NS
        while (true) {
            val head = queue.peekFirst() ?: break
            if (head.enqueuedNs >= cutoff) break
            if (queue.pollFirst() != null) dropped.incrementAndGet()
        }
    }

    private fun requeue(batch: List<Entry>) {
        for (i in batch.indices.reversed()) queue.addFirst(batch[i])
    }

    private fun loop() {
        val batch = ArrayList<Entry>(MAX_BATCH)
        while (running) {
            var socket: Socket? = null
            try {
                socket = Socket()
                socket.keepAlive = true
                socket.connect(InetSocketAddress(host, port), 5000)
                connects++
                connected = true
                lastError = null
                val out = BufferedOutputStream(socket.getOutputStream(), 1 shl 16)
                while (running) {
                    batch.clear()
                    val first = queue.pollFirst(500, TimeUnit.MILLISECONDS) ?: continue
                    batch.add(first)
                    queue.drainTo(batch, MAX_BATCH - 1)
                    try {
                        for (e in batch) out.write(e.bytes)
                        out.flush()
                    } catch (e: IOException) {
                        requeue(batch)
                        throw e
                    }
                    sent.addAndGet(batch.size.toLong())
                }
            } catch (e: InterruptedException) {
                // stop() requested
            } catch (e: Exception) {
                lastError = e.javaClass.simpleName + ": " + e.message
            } finally {
                connected = false
                try { socket?.close() } catch (_: IOException) {}
            }
            if (running) {
                try { Thread.sleep(1000) } catch (_: InterruptedException) {}
            }
        }
    }
}
