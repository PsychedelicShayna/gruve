package dev.shayna.voiceportal

import android.test.AndroidTestCase
import java.net.ConnectException
import java.net.SocketTimeoutException
import java.net.UnknownHostException
import java.security.cert.CertificateException
import javax.net.ssl.SSLHandshakeException

class InputFailureTest : AndroidTestCase() {
    fun testRetryMessagesOmitNetworkDetails() {
        val detail = "example.invalid:51006"
        assertEquals("PC not found · Retrying…", inputFailure(UnknownHostException(detail)))
        assertEquals("Input offline · Retrying…", inputFailure(ConnectException(detail)))
        assertEquals("PC rejected input\n≡ › Setup", inputFailure(InputRejected(2)))
        assertEquals("Input unavailable\nCheck the PC", inputFailure(InputRejected(5)))
        assertEquals("PC input busy\nRetrying…", inputFailure(InputRejected(7)))
        assertEquals("PC input unavailable\nRetrying…", inputFailure(InputRejected(1)))
        val timeout = SSLHandshakeException(detail).apply { initCause(SocketTimeoutException(detail)) }
        val pin = SSLHandshakeException(detail).apply { initCause(CertificateException(detail)) }
        assertEquals("PC timed out · Retrying…", inputFailure(timeout))
        assertEquals("Check PC identity\n≡ › Setup", inputFailure(pin))
    }
}
