package dev.shayna.voiceportal

import android.test.AndroidTestCase
import com.google.zxing.BarcodeFormat
import com.google.zxing.qrcode.QRCodeWriter

class ScannerTest : AndroidTestCase() {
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
