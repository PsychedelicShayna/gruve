import dev.shayna.voiceportal.ClipboardFrame
import dev.shayna.voiceportal.ClipboardSender
import dev.shayna.voiceportal.PinnedTls
import dev.shayna.voiceportal.SecureAudio
import java.io.DataInputStream
import java.io.File
import java.net.InetAddress
import java.net.ServerSocket
import java.security.KeyStore
import java.security.MessageDigest
import java.util.concurrent.atomic.AtomicInteger
import javax.net.ssl.KeyManagerFactory
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLServerSocket
import javax.net.ssl.SSLSocket
import kotlin.concurrent.thread

fun main(args: Array<String>) {
    val rows = File(args[0]).readLines().filter { it.isNotEmpty() && !it.startsWith("#") }.map { it.split('|') }
    val first = rows.first()
    val audio = SecureAudio(unhex(first[0]), unhex(first[1]), unhex(first[2]), 600000)
    val packet = ByteArray(SecureAudio.HEADER + unhex(first[4]).size + SecureAudio.TAG)
    for (row in rows) {
        unhex(row[4]).copyInto(packet, SecureAudio.HEADER)
        val sequence = audio.seal(packet, unhex(row[4]).size)
        check(sequence.toLong() == row[3].toLong(16))
        check(packet.contentEquals(unhex(row[5]))) { "Go/JDK AES-GCM vector mismatch" }
    }
    check(throwsIae { SecureAudio(ByteArray(16), ByteArray(16), ByteArray(8), 600000) })
    check(throwsIae { SecureAudio(ByteArray(16), ByteArray(32), ByteArray(8), 600001) })

    val store = KeyStore.getInstance("PKCS12")
    File(args[1]).inputStream().use { store.load(it, "test-only-password".toCharArray()) }
    val manager = KeyManagerFactory.getInstance(KeyManagerFactory.getDefaultAlgorithm())
    manager.init(store, "test-only-password".toCharArray())
    val context = SSLContext.getInstance("TLS").apply { init(manager.keyManagers, null, null) }
    val pin = hex(MessageDigest.getInstance("SHA-256").digest(store.getCertificate("portal").publicKey.encoded))
    val secret = "abcd".repeat(8)
    val frame = ClipboardFrame.encode(6, secret, "encrypted clipboard café")

    fun receive(expected: Boolean, selectedPin: String, host: String = "127.0.0.1") {
        val listener = context.serverSocketFactory.createServerSocket(0, 1, InetAddress.getLoopbackAddress()) as SSLServerSocket
        val received = AtomicInteger()
        var failure: Throwable? = null
        val worker = thread {
            try {
                (listener.accept() as SSLSocket).use { socket ->
                    socket.soTimeout = 3000
                    socket.startHandshake()
                    val bytes = ByteArray(frame.size)
                    DataInputStream(socket.getInputStream()).readFully(bytes)
                    if (bytes.contentEquals(frame)) received.set(bytes.size)
                    socket.getOutputStream().write(0)
                }
            } catch (e: Exception) { if (expected) failure = e }
        }
        val result = ClipboardSender.send(host, listener.localPort, frame, selectedPin)
        worker.join(5000); listener.close()
        check(!worker.isAlive && failure == null) { "TLS receiver failed: $failure" }
        if (expected) check(result.ok && received.get() == frame.size)
        else check(!result.ok && received.get() == 0) { "Wrong pin disclosed application bytes" }
    }
    receive(true, pin)
    receive(false, "00".repeat(32))
    receive(true, pin) // A previous failed pin must not poison or bypass the identity cache.
    receive(true, pin, "localhost") // DNS alias need not match CN=voiceportal-test: only the pin identifies it.

    // The old cleartext daemon cannot trigger a fallback carrying the token.
    val plain = ServerSocket(0, 1, InetAddress.getLoopbackAddress())
    var clientHello = byteArrayOf()
    val worker = thread {
        plain.accept().use { socket ->
            socket.soTimeout = 3000
            val input = DataInputStream(socket.getInputStream())
            val header = ByteArray(5); input.readFully(header)
            val size = ((header[3].toInt() and 255) shl 8) or (header[4].toInt() and 255)
            check(size <= 16384)
            val body = ByteArray(size); input.readFully(body)
            clientHello = header + body
            socket.getOutputStream().write("VPCR-cleartext-is-forbidden".toByteArray())
        }
    }
    val rejected = ClipboardSender.send("127.0.0.1", plain.localPort, frame, pin)
    worker.join(5000); plain.close()
    check(!rejected.ok && clientHello.first().toInt() == 22)
    check(!String(clientHello, Charsets.ISO_8859_1).contains(secret))
    check(runCatching { PinnedTls.normalizePin("") }.isFailure)
    check(runCatching { PinnedTls.normalizePin("trust-first-use") }.isFailure)

    // Report provider cost, not a machine-dependent pass/fail threshold.
    val bench = SecureAudio(unhex(first[0]), unhex(first[1]), unhex(first[2]), 600000)
    val full = ByteArray(32 + 1920 + 16)
    repeat(1000) { bench.seal(full, 1920) }
    val bean = java.lang.management.ManagementFactory.getThreadMXBean() as? com.sun.management.ThreadMXBean
    val before = bean?.getThreadAllocatedBytes(Thread.currentThread().id) ?: 0
    val start = System.nanoTime()
    repeat(10000) { bench.seal(full, 1920) }
    val elapsed = System.nanoTime() - start
    val allocated = (bean?.getThreadAllocatedBytes(Thread.currentThread().id) ?: 0) - before
    println("AES-GCM 1920B: ${elapsed / 10000} ns/frame; ${allocated / 10000} provider bytes/frame; reused app buffers")
    println("Pinned TLS clipboard, wrong pin/no disclosure, cleartext rejection, and Go/JDK audio vectors passed")
}
