package dev.shayna.voiceportal

import android.test.AndroidTestCase
import java.io.ByteArrayOutputStream
import java.io.DataInputStream
import java.io.DataOutputStream

class PairingTest : AndroidTestCase() {
    private val code = "e".repeat(64)
    private val pin = "a".repeat(64)
    private val offer = """VP1:{"hosts":["192.0.2.1","2001:db8::2"],"port":51000,"pin":"$pin","code":"$code"}"""
    private val audio = """"port":51001,"token":"fixture""""
    private val remote = """"input_port":51006,"input_token":"${"1".repeat(32)}""""

    fun testOfferHasOnlyBoundedNumericRoutes() {
        val parsed = PairingProtocol.parse(offer)
        assertEquals(listOf("192.0.2.1", "2001:db8::2"), parsed.hosts)
        assertEquals(51000, parsed.port)
        assertEquals(pin, parsed.pin)
        assertEquals(code, parsed.code)
        for (invalid in listOf(
            offer.drop(4), offer + "{}", offer.replace("VP1", "VP2"),
            offer.replace(code, "g".repeat(64)), offer.replace(pin, "a".repeat(63)),
            offer.replace("51000", "0"), offer.replace("51000", "65536"), offer.replace("51000", "\"1\""),
            offer.replace("51000", "1.5"), offer.replace("51000", "1,\"port\":2"),
            offer.replace("51000", "1,\"token\":\"fixture\""),
            offer.replaceAfter("[", offer.substringAfter("2001:db8::2\"")),
            offer.replace("192.0.2.1", (1..8).joinToString("\",\"") { "192.0.2.$it" }),
        ) + listOf("host.example", "0.0.0.0", "224.0.0.1", "::", "169.254.1.1", "fe80::1",
            "fe80::2%wlan0", "2001:db8:0::2", "[::1]", "127.1", "1.2.3.999").map { offer.replace("192.0.2.1", it) }) {
            assertTrue(runCatching { PairingProtocol.parse(invalid) }.isFailure)
        }
    }

    private fun receive(body: String, size: Int = body.toByteArray().size, save: (PairProfile) -> Boolean): PairResult {
        val bytes = ByteArrayOutputStream()
        DataOutputStream(bytes).apply {
            writeBytes("VPR1")
            writeInt(size)
            write(body.toByteArray())
        }
        val parsed = PairingProtocol.parse(offer)
        return PairingProtocol.receive(DataInputStream(bytes.toByteArray().inputStream()), parsed, parsed.hosts[1], save)
    }

    fun testSaveCompleteProfileOnlyOnSuccess() {
        var saves = 0
        assertEquals(PairResult.SAVED, receive("""{"status":"ok",$audio,$remote}""") {
            assertEquals("2001:db8::2", it.host)
            assertEquals(pin, it.pin)
            assertEquals("fixture", it.token)
            assertEquals(51001, it.port)
            assertEquals(51006, it.inputPort)
            assertEquals("1".repeat(32), it.inputToken)
            saves++
            true
        })
        assertEquals(PairResult.SAVE_FAILED, receive("""{"status":"ok",$audio}""") {
            assertNull(it.inputToken)
            assertNull(it.inputPort)
            saves++
            false
        })
        assertEquals(2, saves)
    }

    fun testExpiredUsedAndInvalidNeverSave() {
        for ((status, expected) in mapOf("expired" to PairResult.EXPIRED, "used" to PairResult.USED,
            "invalid" to PairResult.INVALID_CODE, "unexpected" to PairResult.INVALID_REPLY)) {
            assertEquals(expected, receive("""{"status":"$status"}""") { error("Unexpected profile") })
        }
    }

    fun testMalformedOrPartialReplyNeverSaves() {
        var saves = 0
        val ok = """{"status":"ok",$audio}"""
        for (body in listOf(ok + "{}", ok.replace("fixture", ""), ok.replace("fixture", "α".repeat(17)),
            ok.replace("fixture", " fixture"), ok.replace("fixture", "\u0000"),
            ok.replace("51001", "0"), ok.replace("51001", "1,\"port\":2"),
            """{"status":"ok",$audio,"input_port":1}""", """{"status":"ok",$remote}""",
            """{"status":"ok",$audio,$remote}""".replace("fixture", "1".repeat(32)),
            """{"status":"ok",$audio,$remote}""".replace("1".repeat(32), "x".repeat(32)))) {
            assertTrue(runCatching { receive(body) { saves++; true } }.isFailure)
        }
        for (size in listOf(-1, 1, ok.length + 1, 4097)) {
            assertTrue(runCatching { receive(ok, size) { saves++; true } }.isFailure)
        }
        assertEquals(0, saves)
    }
}
