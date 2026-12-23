package dev.shayna.voiceportal

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.test.AndroidTestCase
import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.IOException
import java.net.InetAddress
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.MessageDigest
import java.util.UUID
import java.util.concurrent.FutureTask
import java.util.concurrent.TimeUnit
import javax.net.ssl.KeyManagerFactory
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLServerSocket

/** A disposable loopback peer. Never load a production certificate or connect outside the emulator. */
class PairingTlsTest : AndroidTestCase() {
    private val code = "e".repeat(64)
    private val loopback = "127.0.0.1"

    private fun withPeer(test: (SSLServerSocket, String) -> Unit) {
        val alias = "pair-test-" + UUID.randomUUID()
        val keys = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        try {
            val generator = KeyPairGenerator.getInstance("EC", "AndroidKeyStore")
            generator.initialize(KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_SIGN or KeyProperties.PURPOSE_VERIFY)
                .setDigests(KeyProperties.DIGEST_NONE, KeyProperties.DIGEST_SHA256).build())
            val pub = generator.generateKeyPair().public
            val pin = MessageDigest.getInstance("SHA-256").digest(pub.encoded).joinToString("") { "%02x".format(it) }
            val managers = KeyManagerFactory.getInstance(KeyManagerFactory.getDefaultAlgorithm())
            managers.init(keys, null)
            val context = SSLContext.getInstance("TLS").apply { init(managers.keyManagers, null, null) }
            val listener = context.serverSocketFactory.createServerSocket(0, 2, InetAddress.getByName(loopback)) as SSLServerSocket
            listener.use {
                it.soTimeout = 5000
                test(it, pin)
            }
        } finally {
            keys.deleteEntry(alias)
        }
    }

    fun testAccessDenialRequiresCompletePinnedHealthReply() = withPeer { listener, pin ->
        for (scenario in listOf("denied", "truncated", "wrong pin", "disabled")) {
            val peer = FutureTask {
                listener.accept().use {
                    it.soTimeout = 5000
                    val input = DataInputStream(it.getInputStream())
                    if (scenario == "wrong pin") {
                        try { assertEquals(-1, input.read()) } catch (_: IOException) { }
                    } else {
                        val request = ByteArray(52)
                        input.readFully(request)
                        assertEquals(PortalProtocol.HEALTH, request[5].toInt())
                        DataOutputStream(it.getOutputStream()).apply {
                            writeBytes("VPCR")
                            write(byteArrayOf(1, PortalProtocol.HEALTH.toByte(), if (scenario == "disabled") 3 else 2, 0))
                            writeInt(2)
                            if (scenario != "truncated") writeBytes("{}")
                            flush()
                        }
                    }
                }
            }
            Thread(peer).start()
            val identity = if (scenario == "wrong pin") "0".repeat(64) else pin
            val result = Doctor.check(Doctor.Target("test", loopback, listener.localPort, "fixture", identity))
            peer.get(6, TimeUnit.SECONDS)
            val expected = when (scenario) { "denied" -> 2; "disabled" -> 3; else -> null }
            assertEquals(expected, result.accessStatus)
        }
    }

    fun testWrongPinReleasesNothing() = withPeer { listener, _ ->
        val received = FutureTask {
            listener.accept().use {
                it.soTimeout = 5000
                try { it.getInputStream().read() >= 0 } catch (_: IOException) { false }
            }
        }
        Thread(received).start()
        val offer = PairOffer(listOf(loopback), listener.localPort, "0".repeat(64), code)
        assertEquals(PairResult.IDENTITY, PairingClient().redeem(offer) { fail(); false })
        assertFalse(received.get(6, TimeUnit.SECONDS))
    }

    fun testCancelBeforeRedeem() = withPeer { listener, pin ->
        val client = PairingClient()
        assertTrue(client.cancel())
        val offer = PairOffer(listOf(loopback), listener.localPort, pin, code)
        assertEquals(PairResult.CANCELLED, client.redeem(offer) { fail(); false })
    }

    fun testCancelAfterRequestPreventsSaveEvenBeforeSocketCleanup() = withPeer { listener, pin ->
        val client = PairingClient()
        val peer = FutureTask {
            listener.accept().use { socket ->
                socket.soTimeout = 5000
                val input = DataInputStream(socket.getInputStream())
                val request = ByteArray(68)
                input.readFully(request)
                assertEquals("VPP1" + code, String(request))

                // Model a tap before the cleanup thread runs. A valid reply can still arrive.
                assertTrue(client.cancel())
                val body = """{"status":"ok","port":51001,"token":"fixture"}""".toByteArray()
                DataOutputStream(socket.getOutputStream()).apply {
                    writeBytes("VPR1")
                    writeInt(body.size)
                    write(body)
                    flush()
                }
                input.read()
            }
        }
        Thread(peer).start()
        val offer = PairOffer(listOf(loopback), listener.localPort, pin, code)
        var saves = 0
        assertEquals(PairResult.INTERRUPTED, client.redeem(offer) { saves++; true })
        assertEquals(-1, peer.get(6, TimeUnit.SECONDS))
        assertEquals(0, saves)
    }

    fun testFallbackAndConfirmationOnlyAfterSave() = withPeer { listener, pin ->
        for (save in listOf(false, true)) {
            val confirmed = FutureTask {
                listener.accept().use {
                    it.soTimeout = 5000
                    val input = DataInputStream(it.getInputStream())
                    val request = ByteArray(68)
                    input.readFully(request)
                    assertEquals("VPP1" + code, String(request))
                    val body = """{"status":"ok","port":51001,"token":"fixture"}""".toByteArray()
                    DataOutputStream(it.getOutputStream()).apply {
                        writeBytes("VPR1")
                        writeInt(body.size)
                        write(body)
                        flush()
                    }
                    if (save) input.readInt() == 0x56504131 else input.read() == -1
                }
            }
            Thread(confirmed).start()
            val offer = PairOffer(listOf("::1", loopback), listener.localPort, pin, code)
            var saves = 0
            val result = PairingClient().redeem(offer) {
                assertEquals(loopback, it.host)
                saves++
                save
            }
            assertTrue(confirmed.get(6, TimeUnit.SECONDS))
            assertEquals(if (save) PairResult.SAVED else PairResult.SAVE_FAILED, result)
            assertEquals(1, saves)
        }
    }
}
