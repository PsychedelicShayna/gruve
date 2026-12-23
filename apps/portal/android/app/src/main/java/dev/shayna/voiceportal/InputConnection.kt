package dev.shayna.voiceportal

import java.io.DataInputStream
import java.net.Socket
import java.net.SocketTimeoutException
import java.net.UnknownHostException
import java.security.cert.CertificateException
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.TimeUnit
import javax.net.ssl.SSLPeerUnverifiedException

internal class InputRejected(val status: Int) : Exception()

/** Raw socket exceptions can contain addresses, ports and network names. */
internal fun inputFailure(error: Exception): String {
    val causes = generateSequence<Throwable>(error) { it.cause }.take(8).toList()
    return when {
        causes.any { it is CertificateException || it is SSLPeerUnverifiedException } -> "Check PC identity\n≡ › Setup"
        error is InputRejected && error.status == 5 -> "Input unavailable\nCheck the PC"
        error is InputRejected && error.status == 7 -> "PC input busy\nRetrying…"
        error is InputRejected && error.status == 2 -> "PC rejected input\n≡ › Setup"
        error is InputRejected -> "PC input unavailable\nRetrying…"
        error is UnknownHostException -> "PC not found · Retrying…"
        causes.any { it is SocketTimeoutException } -> "PC timed out · Retrying…"
        else -> "Input offline · Retrying…"
    }
}

/** Live pinned-TLS input, reconnecting without replaying uncertain or disconnected events. */
class InputConnection(private val pin: String, @Volatile var report: (Boolean, String) -> Unit) {
    data class Command(val op: Int, val data: ByteArray)
    private data class Event(val op: Int, val data: ByteArray, val sequence: List<Command>? = null)
    private val events = ArrayBlockingQueue<Event>(16)
    private val state = Object()
    @Volatile private var running = false
    @Volatile private var socket: Socket? = null
    @Volatile private var inFlight = false
    val pendingCount: Int get() = events.size + if (inFlight) 1 else 0
    @Volatile var connected = false
        private set

    fun start(host: String, port: Int, token: String) {
        check(!running)
        running = true
        Thread({
            report(false, "Connecting…")
            while (running) {
                try {
                    PinnedTls.connect(host, port, pin, 2000, 2000, opened = {
                        socket = it
                        if (!running) it.close()
                    }).use { s ->
                        if (!running) return@use
                        val input = DataInputStream(s.getInputStream())
                        fun request(op: Int, data: ByteArray = byteArrayOf()) {
                            val responseTimeout = if (op == PortalProtocol.TEXT) {
                                (3_000L + data.size * 20L).coerceAtMost(Int.MAX_VALUE.toLong()).toInt()
                            } else 2_000
                            s.soTimeout = responseTimeout
                            try {
                                PortalProtocol.send(s.getOutputStream(), op, token, data)
                                val reply = PortalProtocol.reply(input, op)
                                if (reply.status != 0) throw InputRejected(reply.status)
                            } finally {
                                s.soTimeout = 2_000
                            }
                        }
                        request(PortalProtocol.OPEN)
                        synchronized(state) {
                            if (!running) return@use
                            connected = true
                        }
                        report(true, "Connected · pinned TLS")
                        while (running) {
                            val event = events.poll(1, TimeUnit.SECONDS)
                            if (!running) break
                            inFlight = true
                            try {
                                if (event == null) request(PortalProtocol.HEARTBEAT)
                                else if (event.sequence == null) request(event.op, event.data)
                                else {
                                    var index = 0
                                    while (running && index < event.sequence.size) {
                                        val command = event.sequence[index]
                                        if (command.op != PortalProtocol.KEY) {
                                            request(command.op, command.data)
                                            index++
                                            continue
                                        }
                                        // Bound the in-flight window, not the operator's macro length.
                                        val start = index
                                        val output = s.getOutputStream()
                                        while (index < event.sequence.size && index - start < 64 &&
                                            event.sequence[index].op == PortalProtocol.KEY) {
                                            output.write(PortalProtocol.frame(PortalProtocol.KEY, token, event.sequence[index].data))
                                            index++
                                        }
                                        output.flush()
                                        repeat(index - start) {
                                            val reply = PortalProtocol.reply(input, PortalProtocol.KEY)
                                            if (reply.status != 0) throw InputRejected(reply.status)
                                        }
                                    }
                                }
                            } finally { inFlight = false }
                        }
                    }
                } catch (e: Exception) {
                    if (running) report(false, inputFailure(e))
                } finally {
                    synchronized(state) { connected = false; inFlight = false; socket = null; events.clear() }
                }
                synchronized(state) { if (running) state.wait(1000) }
            }
            report(false, "Disconnected")
        }, "voiceportal-input").start()
    }

    /** Motion/scroll retain their accumulated deltas until the transport can accept them. */
    fun trySend(op: Int, data: ByteArray): Boolean = synchronized(state) {
        connected && pendingCount < 2 && events.offer(Event(op, data))
    }

    /** A whole macro owns one queue entry; later pointer/key events cannot interleave it. */
    fun sendSequence(commands: List<Command>): Boolean {
        require(commands.isNotEmpty())
        return synchronized(state) {
            connected && events.offer(Event(0, byteArrayOf(), commands))
        }
    }

    fun sendBatch(chords: List<ByteArray>): Boolean =
        sendSequence(chords.map { Command(PortalProtocol.KEY, it) })

    /** Committed IME text is sent once, only on the currently connected socket. */
    fun sendText(text: String): Boolean = synchronized(state) {
        connected && events.offer(Event(PortalProtocol.TEXT, PortalProtocol.text(text)))
    }

    /** Only a host-configured action name travels over the wire, never a command. */
    fun sendAction(name: String): Boolean = synchronized(state) {
        connected && events.offer(Event(PortalProtocol.ACTION, PortalProtocol.action(name)))
    }

    fun send(op: Int, data: ByteArray) { enqueue(Event(op, data)) }

    private fun enqueue(event: Event) {
        synchronized(state) {
            if (!connected) return
            // Never lose a button-up while keeping a held drag alive.
            if (!events.offer(event)) {
                connected = false
                events.clear()
                runCatching { socket?.close() }
            }
        }
    }

    fun close() {
        synchronized(state) {
            running = false; connected = false
            runCatching { socket?.close() }
            events.clear(); state.notifyAll()
        }
    }
}
