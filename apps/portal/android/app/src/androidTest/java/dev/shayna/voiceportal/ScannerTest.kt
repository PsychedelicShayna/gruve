package dev.shayna.voiceportal

import android.test.AndroidTestCase
import com.google.zxing.BarcodeFormat
import com.google.zxing.qrcode.QRCodeWriter
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

class ScannerTest : AndroidTestCase() {
    fun testRotationQueuesReleaseBeforeReopenAndSkipsStaleFrames() {
        val decoding = CountDownLatch(1)
        val resume = CountDownLatch(1)
        val reopened = CountDownLatch(1)
        val events = java.util.Collections.synchronizedList(mutableListOf<String>())
        var decoder: Thread? = null
        var opener: Thread? = null
        val first = CameraWorker { events.add("release") }
        first.post {
            decoder = Thread.currentThread()
            decoding.countDown()
            resume.await(5, TimeUnit.SECONDS)
        }
        try {
            assertTrue(decoding.await(5, TimeUnit.SECONDS))
            first.post { events.add("stale frame") }
            first.close()
            val second = CameraWorker { events.add("second release") }
            try {
                second.post {
                    opener = Thread.currentThread()
                    events.add("reopen")
                    reopened.countDown()
                }
                resume.countDown()
                assertTrue(reopened.await(5, TimeUnit.SECONDS))
                assertSame(decoder, opener)
                assertEquals(listOf("release", "reopen"), events)
            } finally {
                second.close()
            }
        } finally {
            resume.countDown()
            first.close()
        }
    }

    fun testUnrelatedQrIsIgnored() {
        val qr = QRCodeWriter().encode("https://example.invalid/", BarcodeFormat.QR_CODE, 256, 256)
        val frame = ByteArray(256 * 256) { if (qr[it % 256, it / 256]) 0 else -1 }
        assertNull(readPairCode(frame, 256, 256))
    }

    fun testOfflineQrInRotatedPreview() {
        val text = "VP1:" + "synthetic".repeat(40)
        val qr = QRCodeWriter().encode(text, BarcodeFormat.QR_CODE, 512, 512)
        val frame = ByteArray(960 * 720 * 3 / 2) { -1 }
        assertNull(readPairCode(frame, 960, 720))
        for (y in 0 until 512) for (x in 0 until 512) {
            if (qr[x, y]) frame[(104 + x) * 960 + 224 + (511 - y)] = 0
        }
        assertEquals(text, readPairCode(frame, 960, 720))
    }
}
