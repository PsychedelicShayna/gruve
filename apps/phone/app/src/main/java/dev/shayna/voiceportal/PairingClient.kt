package dev.shayna.voiceportal

import java.io.Closeable
import java.io.DataInputStream
import java.io.IOException
import java.net.Socket
import java.security.cert.CertificateException
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference
import javax.net.ssl.SSLPeerUnverifiedException

/** Single use. Race only pinned handshakes. Only the caller may send the code. */
internal class PairingClient : Closeable {
    private val sockets = mutableSetOf<Socket>()
    private val ready = CountDownLatch(1)
    private val started = AtomicBoolean()
    private val finished = AtomicBoolean()

    /** Safe on the UI thread. A profile commit that already started still owns the result. */
    fun cancel(): Boolean {
        if (!finished.compareAndSet(false, true)) return false
        ready.countDown()
        return true
    }

    /** Socket cleanup may block. Call cancel() before scheduling this off the UI thread. */
    override fun close() {
        cancel()
        val active = synchronized(sockets) { sockets.toList() }
        active.forEach { runCatching { it.close() } }
    }

    /** Run off the UI thread. [save] must persist the complete profile before returning true. */
    fun redeem(offer: PairOffer, save: (PairProfile) -> Boolean): PairResult {
        check(started.compareAndSet(false, true))
        val pool = Executors.newScheduledThreadPool(offer.hosts.size + 1)
        val winner = AtomicReference<Pair<String, Socket>>()
        val pinFailure = AtomicBoolean()
        val timeout = AtomicBoolean()
        val pending = AtomicInteger(offer.hosts.size)
        try {
            pool.schedule({
                timeout.set(true)
                close()
            }, 12, TimeUnit.SECONDS)
            offer.hosts.forEachIndexed { index, host ->
                pool.schedule({
                    try {
                        if (finished.get() || winner.get() != null) return@schedule
                        val socket = PinnedTls.connect(host, offer.port, offer.pin, 2500, 4000) {
                            synchronized(sockets) {
                                check(!finished.get())
                                sockets.add(it)
                            }
                        }
                        if (winner.compareAndSet(null, host to socket)) ready.countDown()
                        else socket.close()
                    } catch (e: Exception) {
                        if (generateSequence<Throwable>(e) { it.cause }.any {
                                it is CertificateException || it is SSLPeerUnverifiedException
                            }) pinFailure.set(true)
                    } finally {
                        if (pending.decrementAndGet() == 0) ready.countDown()
                    }
                }, index * 350L, TimeUnit.MILLISECONDS)
            }
            ready.await()
            if (finished.get() && !timeout.get()) return PairResult.CANCELLED
            val (host, socket) = winner.get() ?: return if (pinFailure.get()) PairResult.IDENTITY else PairResult.UNREACHABLE
            if (finished.get()) return PairResult.INTERRUPTED
            return exchange(socket, offer, host, save)
        } catch (_: IOException) {
            return PairResult.INTERRUPTED
        } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
            return PairResult.CANCELLED
        } finally {
            pool.shutdownNow()
            close()
        }
    }

    private fun exchange(socket: Socket, offer: PairOffer, host: String, save: (PairProfile) -> Boolean): PairResult {
        val out = socket.getOutputStream()
        out.write(("VPP1" + offer.code).toByteArray(Charsets.US_ASCII))
        out.flush()
        val result = try {
            PairingProtocol.receive(DataInputStream(socket.getInputStream()), offer, host) {
                if (!finished.compareAndSet(false, true)) throw IOException()
                runCatching { save(it) }.getOrDefault(false)
            }
        } catch (_: IOException) {
            return PairResult.INTERRUPTED
        } catch (_: Exception) {
            return PairResult.INVALID_REPLY
        }
        if (result != PairResult.SAVED) return result
        return try {
            out.write("VPA1".toByteArray(Charsets.US_ASCII))
            out.flush()
            PairResult.SAVED
        } catch (_: IOException) {
            PairResult.SAVED_NO_ACK
        }
    }
}
