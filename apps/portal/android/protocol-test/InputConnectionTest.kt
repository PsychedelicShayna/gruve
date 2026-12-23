import dev.shayna.voiceportal.InputConnection
import dev.shayna.voiceportal.PortalProtocol
import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.File
import java.net.InetAddress
import java.net.SocketTimeoutException
import java.nio.ByteBuffer
import java.security.KeyStore
import java.security.MessageDigest
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference
import javax.net.ssl.KeyManagerFactory
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLServerSocket
import javax.net.ssl.SSLSocket
import kotlin.concurrent.thread

private fun awaitInput(latch: CountDownLatch) {
    check(latch.await(8, TimeUnit.SECONDS)) { "Input lifecycle timed out" }
}

fun main(args: Array<String>) {
    val store = KeyStore.getInstance("PKCS12")
    File(args[0]).inputStream().use { store.load(it, "test-only-password".toCharArray()) }
    val manager = KeyManagerFactory.getInstance(KeyManagerFactory.getDefaultAlgorithm())
    manager.init(store, "test-only-password".toCharArray())
    val context = SSLContext.getInstance("TLS").apply { init(manager.keyManagers, null, null) }
    val pin = hex(MessageDigest.getInstance("SHA-256").digest(store.getCertificate("portal").publicKey.encoded))
    val token = "abcd".repeat(8)
    fun listener() = (context.serverSocketFactory.createServerSocket(0, 4, InetAddress.getLoopbackAddress()) as SSLServerSocket).apply { soTimeout = 8000 }
    fun request(input: DataInputStream): Pair<Int, ByteArray> {
        val header = ByteArray(44)
        input.readFully(header)
        check(String(header, 0, 4, Charsets.US_ASCII) == "VPCT" && header[4].toInt() == 1)
        check(header.copyOfRange(12, 44).contentEquals(token.toByteArray())) { "Input authentication mismatch" }
        val size = ByteBuffer.wrap(header).getInt(8)
        check(size in 0..PortalProtocol.MAX_TEXT)
        val body = ByteArray(size)
        input.readFully(body)
        return (header[5].toInt() and 255) to body
    }
    fun reply(socket: SSLSocket, op: Int) {
        DataOutputStream(socket.getOutputStream()).apply {
            writeBytes("VPCR"); writeByte(1); writeByte(op); writeByte(0); writeByte(0)
            writeInt(2); writeBytes("{}"); flush()
        }
    }

    val server = listener()
    val firstConnected = CountDownLatch(1)
    val firstEvent = CountDownLatch(1)
    val dropFirst = CountDownLatch(1)
    val secondOpen = CountDownLatch(1)
    val allowSecond = CountDownLatch(1)
    val secondConnected = CountDownLatch(1)
    val freshReceived = CountDownLatch(1)
    val stopped = CountDownLatch(1)
    val failure = AtomicReference<Throwable?>()
    var connections = 0
    val link = InputConnection(pin) { connected, message ->
        if (connected) {
            connections++
            if (connections == 1) firstConnected.countDown() else secondConnected.countDown()
        }
        if (message == "Disconnected") stopped.countDown()
    }
    val uncertain = PortalProtocol.chord(2, 0)
    val disconnected = PortalProtocol.chord(3, 0)
    val fresh = PortalProtocol.chord(1, 0)
    val text = "café\n\t\"quoted\" \uD83D\uDE00"
    val worker = thread(isDaemon = true) {
        try {
            (server.accept() as SSLSocket).use { socket ->
                socket.soTimeout = 5000
                val input = DataInputStream(socket.getInputStream())
                check(request(input).first == PortalProtocol.OPEN)
                reply(socket, PortalProtocol.OPEN)
                var event = request(input)
                while (event.first == PortalProtocol.HEARTBEAT) {
                    reply(socket, event.first); event = request(input)
                }
                check(event.first == PortalProtocol.KEY && event.second.contentEquals(uncertain))
                firstEvent.countDown()
                awaitInput(dropFirst)
                // Receipt without an ACK leaves the outcome uncertain. Disconnect now.
            }
            (server.accept() as SSLSocket).use { socket ->
                socket.soTimeout = 5000
                val input = DataInputStream(socket.getInputStream())
                check(request(input).first == PortalProtocol.OPEN)
                secondOpen.countDown()
                awaitInput(allowSecond)
                reply(socket, PortalProtocol.OPEN)
                var event = request(input)
                while (event.first == PortalProtocol.HEARTBEAT) {
                    reply(socket, event.first); event = request(input)
                }
                check(event.first == PortalProtocol.KEY && event.second.contentEquals(fresh)) { "Uncertain/disconnected input replayed" }
                reply(socket, PortalProtocol.KEY)
                event = request(input)
                check(event.first == PortalProtocol.TEXT && event.second.contentEquals(PortalProtocol.text(text))) { "Committed Unicode text changed or replayed" }
                reply(socket, PortalProtocol.TEXT)
                event = request(input)
                check(event.first == PortalProtocol.ACTION && event.second.contentEquals(PortalProtocol.action("stt"))) { "Action name changed or replayed" }
                reply(socket, PortalProtocol.ACTION)
                // Require a heartbeat after the fresh key: any duplicate/replayed key fails.
                check(request(input).first == PortalProtocol.HEARTBEAT) { "Fresh input duplicated" }
                reply(socket, PortalProtocol.HEARTBEAT)
                freshReceived.countDown()
                val afterClose = try { input.read() }
                    catch (e: SocketTimeoutException) { throw e }
                    catch (_: java.io.IOException) { -1 }
                check(afterClose == -1) { "Input sent after close" }
            }
            server.soTimeout = 1500
            try {
                server.accept().use { error("close allowed another reconnect") }
            } catch (_: SocketTimeoutException) { }
        } catch (e: Throwable) { failure.set(e) }
    }
    try {
        link.start("127.0.0.1", server.localPort, token)
        awaitInput(firstConnected)
        link.send(PortalProtocol.KEY, uncertain)
        awaitInput(firstEvent)
        check(link.sendText("queued before drop"))
        check(link.sendAction("queued-before-drop"))
        dropFirst.countDown()
        awaitInput(secondOpen)
        check(!link.connected)
        link.send(PortalProtocol.KEY, disconnected)
        check(!link.sendText("disconnected text"))
        check(!link.sendAction("disconnected-action"))
        allowSecond.countDown()
        awaitInput(secondConnected)
        link.send(PortalProtocol.KEY, fresh)
        check(link.sendText(text))
        check(link.sendAction("stt"))
        awaitInput(freshReceived)
        link.close()
        awaitInput(stopped)
        worker.join(8000)
        check(!worker.isAlive && failure.get() == null) { "Input receiver lifecycle failed: ${failure.get()?.javaClass?.simpleName}" }
    } finally {
        link.close(); dropFirst.countDown(); allowSecond.countDown(); server.close(); worker.join(8000)
    }

    val wrongServer = listener()
    val checkedPin = CountDownLatch(1)
    val wrongStopped = CountDownLatch(1)
    val wrongFailure = AtomicReference<Throwable?>()
    val pinRejected = CountDownLatch(1)
    val wrong = InputConnection("00".repeat(32)) { _, message ->
        if (message.startsWith("Check PC identity")) pinRejected.countDown()
        if (message == "Disconnected") wrongStopped.countDown()
    }
    val wrongWorker = thread(isDaemon = true) {
        try {
            (wrongServer.accept() as SSLSocket).use { socket ->
                socket.soTimeout = 5000
                try {
                    socket.startHandshake()
                } catch (_: java.net.SocketException) {
                    // TLS 1.3 can still be writing Finished when the client closes.
                    // Require positive evidence of pin rejection on the client below.
                    return@thread
                }
                check(socket.getInputStream().read() == -1) { "Wrong pin disclosed application bytes" }
            }
        } catch (_: javax.net.ssl.SSLException) {
            // Pin rejection terminates TLS before application data can flow.
        } catch (_: java.io.EOFException) {
            // Some providers report the rejected handshake as EOF instead.
        } catch (e: Throwable) { wrongFailure.set(e) }
        finally { checkedPin.countDown() }
    }
    try {
        wrong.start("127.0.0.1", wrongServer.localPort, token)
        awaitInput(checkedPin)
        awaitInput(pinRejected)
        wrong.close()
        awaitInput(wrongStopped)
        wrongWorker.join(8000)
        check(!wrongWorker.isAlive && wrongFailure.get() == null) { "Wrong-pin input disclosure check failed" }
        check(!wrong.connected)
    } finally { wrong.close(); wrongServer.close(); wrongWorker.join(8000) }
    println("Input authenticated reconnect, no uncertain/disconnected replay, fresh delivery, close and wrong-pin disclosure boundaries passed")
}
