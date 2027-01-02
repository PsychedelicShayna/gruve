package dev.shayna.voiceportal

import android.test.AndroidTestCase

class CaptureNoticeTest : AndroidTestCase() {
    private val bottom = "Bottom mic, raw" to null
    private val top = "Top/ear mic" to null

    fun testItSaysWhatHappensToTheSound() {
        assertEquals("Microphone on" to "Sending to Utopia.", captureNotice("Utopia", false, listOf(bottom)))
        assertEquals("Microphone on" to "Sending 2 sources to Utopia.", captureNotice("Utopia", false, listOf(bottom, top)))
        assertEquals("Microphone muted" to "Utopia gets only silence.", captureNotice("Utopia", true, listOf(bottom, top)))
    }

    fun testItNamesWhatStoppedInPlainWords() {
        val broken = top.first to "capture / encrypted transport: AudioRecord failed for source 5"
        assertEquals("Microphone on" to "Sending 1 of 2 sources to Utopia. Top/ear mic stopped: the phone did not hand it over; another app may be using it.",
            captureNotice("Utopia", false, listOf(bottom, broken)))
        assertEquals("Microphone stopped" to "Nothing is sent. Top/ear mic stopped: the phone did not hand it over; another app may be using it.",
            captureNotice("Utopia", true, listOf(broken)))
    }
}
