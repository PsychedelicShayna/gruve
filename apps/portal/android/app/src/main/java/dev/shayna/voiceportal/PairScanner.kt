@file:Suppress("DEPRECATION")

package dev.shayna.voiceportal

import android.graphics.ImageFormat
import android.graphics.Matrix
import android.graphics.SurfaceTexture
import android.hardware.Camera
import android.os.Handler
import android.os.HandlerThread
import android.view.TextureView
import com.google.zxing.BinaryBitmap
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.ReaderException
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeReader
import java.io.Closeable

/** Decode only QR, from luminance bytes in memory. No image capture, files or external intents. */
internal fun readPairCode(bytes: ByteArray, width: Int, height: Int): String? {
    val image = PlanarYUVLuminanceSource(bytes, width, height, 0, 0, width, height, false)
    return try {
        QRCodeReader().decode(BinaryBitmap(HybridBinarizer(image))).text.takeIf { it.startsWith("VP1:") }
    } catch (_: ReaderException) {
        null
    }
}

/** Overlapping scanner lifetimes share one queue until the last camera has been released. */
internal class CameraWorker(private val release: () -> Unit) : Closeable {
    private companion object {
        var shared: Handler? = null
        var users = 0
    }

    private val handler = synchronized(Companion) {
        users++
        shared ?: Handler(HandlerThread("Portal scanner").apply { start() }.looper).also { shared = it }
    }
    @Volatile var closed = false
        private set

    fun post(delayMs: Long = 0, task: () -> Unit) {
        handler.postDelayed({ if (!closed) task() }, delayMs)
    }

    // Called on the UI thread before the next scanner can start.
    override fun close() {
        if (closed) return
        closed = true
        handler.post {
            try {
                release()
            } finally {
                synchronized(Companion) {
                    if (--users == 0) {
                        shared = null
                        handler.looper.quitSafely()
                    }
                }
            }
        }
    }
}

/** The platform Camera API delivers NV21 and all callbacks on the opening thread's Looper. */
internal class PairScanner(
    private val view: TextureView,
    private val found: (String?) -> Unit,
) : Closeable {
    private val worker = CameraWorker { release() }
    private var camera: Camera? = null

    fun start(texture: SurfaceTexture, rotation: Int) {
        worker.post {
            try {
                val info = Camera.CameraInfo()
                val id = (0 until Camera.getNumberOfCameras()).firstOrNull {
                    Camera.getCameraInfo(it, info)
                    info.facing == Camera.CameraInfo.CAMERA_FACING_BACK
                } ?: 0
                Camera.getCameraInfo(id, info)
                val degrees = if (info.facing == Camera.CameraInfo.CAMERA_FACING_FRONT)
                    (360 - (info.orientation + rotation) % 360) % 360
                else (info.orientation - rotation + 360) % 360
                val device = Camera.open(id)
                camera = device
                val params = device.parameters
                val size = params.supportedPreviewSizes.minBy { kotlin.math.abs(it.width * it.height - 1280 * 720) }
                params.setPreviewSize(size.width, size.height)
                params.previewFormat = ImageFormat.NV21
                val modes = params.supportedFocusModes.orEmpty()
                when {
                    Camera.Parameters.FOCUS_MODE_CONTINUOUS_PICTURE in modes ->
                        params.focusMode = Camera.Parameters.FOCUS_MODE_CONTINUOUS_PICTURE
                    Camera.Parameters.FOCUS_MODE_CONTINUOUS_VIDEO in modes ->
                        params.focusMode = Camera.Parameters.FOCUS_MODE_CONTINUOUS_VIDEO
                }
                device.parameters = params
                device.setDisplayOrientation(degrees)
                device.setPreviewTexture(texture)
                device.setErrorCallback { _, _ -> finish(null) }
                view.post {
                    if (!worker.closed && view.width > 0 && view.height > 0) {
                        val ratio = if (degrees % 180 == 0) size.width.toFloat() / size.height else size.height.toFloat() / size.width
                        val factor = ratio * view.height / view.width
                        view.setTransform(Matrix().apply {
                            setScale(minOf(1f, factor), minOf(1f, 1f / factor), view.width / 2f, view.height / 2f)
                        })
                    }
                }
                device.startPreview()
                nextFrame(size.width, size.height)
            } catch (_: Exception) {
                finish(null)
            }
        }
    }

    private fun nextFrame(width: Int, height: Int) {
        if (worker.closed) return
        try {
            camera?.setOneShotPreviewCallback { bytes, _ ->
                if (worker.closed) return@setOneShotPreviewCallback
                val code = bytes?.let { runCatching { readPairCode(it, width, height) }.getOrNull() }
                if (code != null) finish(code)
                else worker.post(120) { nextFrame(width, height) }
            }
        } catch (_: RuntimeException) {
            finish(null)
        }
    }

    private fun finish(code: String?) {
        release()
        view.post { if (!worker.closed) found(code) }
    }

    private fun release() {
        val device = camera ?: return
        camera = null
        runCatching { device.stopPreview() }
        runCatching { device.release() }
    }

    override fun close() = worker.close()
}
