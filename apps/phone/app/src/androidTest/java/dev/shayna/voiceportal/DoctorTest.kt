package dev.shayna.voiceportal

import android.test.AndroidTestCase
import org.json.JSONObject

class DoctorTest : AndroidTestCase() {
    /** The shape that link/go/health.go sends. */
    private fun reply(input: String = ""","actions":["lights","screen-off"]""") = JSONObject("""{"daemon_version":"0.5.0","uptime_ms":5000,
        "audio":{"udp":"listening","receive_loop":"running","output":"no_consumer","source_name":"voiceportal","rate":48000,"channels":1,
        "window_ms":2000,"peer_matches":true,"sequence_seen":true,"token_accepted":true,"accepted_recent":100,"last_packet_age_ms":3,
        "last_sequence":77,"received_total":"1000","written_total":"600","dropped_total":"30","no_consumer_frames":"370","late_total":"4",
        "rejected_total":"5","levels":null,"last_error":null},
        "clipboard":{"enabled":true,"last_error":null},
        "input":{"enabled":true,"backend":"x11"$input,"last_error":{"component":"input","message":"no display","age_ms":4}}}""")

    fun testAReplyCarriesTheHostActions() {
        val pc = Doctor.pc(reply())
        assertEquals(listOf("lights", "screen-off"), pc.actions)
        assertEquals("voiceportal", pc.sourceName)
        assertTrue(pc.inputEnabled && pc.clipboardEnabled)
        assertEquals("no display", pc.inputError)
    }

    fun testAReceiverWithoutActionsHasNone() {
        assertEquals(emptyList<String>(), Doctor.pc(reply("")).actions)
        assertEquals(emptyList<String>(), Doctor.pc(reply(""","actions":[]""")).actions)
        assertEquals(emptyList<String>(), Doctor.pc(JSONObject("""{"audio":{"source_name":"x"}}""")).actions)
    }

    fun testCountersAreReadFromText() {
        assertEquals(Doctor.Counts(1000, 600, 30, 4, 5, 370), Doctor.counts(reply().getJSONObject("audio")))
        // A counter that an older receiver does not send yet.
        assertEquals(Doctor.Counts(7, 0, 0, 0, 0, 0), Doctor.counts(JSONObject("""{"received_total":"7"}""")))
    }

    fun testTheReaderShowsInWhatMoved() {
        val start = Doctor.Counts(1000, 600, 30, 4, 5, 370)
        assertEquals(true, Doctor.reader(start, start.copy(received = 1025, written = 625), "ready"))
        // An app that reads too slowly is still an app that reads.
        assertEquals(true, Doctor.reader(start, start.copy(received = 1025, dropped = 55), "backpressured"))
        assertEquals(false, Doctor.reader(start, start.copy(received = 1025, noConsumer = 395), "no_consumer"))
        // It came or went between the two answers: the last packet counts.
        val both = start.copy(received = 1025, written = 610, noConsumer = 385)
        assertEquals(true, Doctor.reader(start, both, "ready"))
        assertEquals(false, Doctor.reader(start, both, "no_consumer"))
        assertNull(Doctor.reader(start, start, "ready"))
    }

    fun testNoAnswerNamesItsCause() {
        // Nothing listens there: the port is refused at once.
        val target = Doctor.Target("MIC", "127.0.0.1", 9, "t".repeat(32), "a".repeat(64))
        assertEquals(Doctor.Failure.UNREACHABLE, Doctor.check(target).failure)
        assertEquals(Doctor.Failure.IDENTITY, Doctor.check(target.copy(pin = "not a pin")).failure)
    }
}
