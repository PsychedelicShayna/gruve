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
        QRCodeReader().decode(BinaryBitmap(HybridBinarizer(image))).text
    } catch (_: ReaderException) {
        null
    }
}

/** The platform Camera API delivers NV21 and all callbacks on the opening thread's Looper. */
internal class PairScanner(
    private val view: TextureView,
    private val found: (String?) -> Unit,
) : Closeable {
    private val thread = HandlerThread("Portal scanner").apply { start() }
    private val worker = Handler(thread.looper)
    @Volatile private var closed = false
    private var camera: Camera? = null

    fun start(texture: SurfaceTexture, rotation: Int) {
        worker.post {
            if (closed) return@post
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
                if (Camera.Parameters.FOCUS_MODE_CONTINUOUS_PICTURE in params.supportedFocusModes.orEmpty())
                    params.focusMode = Camera.Parameters.FOCUS_MODE_CONTINUOUS_PICTURE
                device.parameters = params
                device.setDisplayOrientation(degrees)
                device.setPreviewTexture(texture)
                device.setErrorCallback { _, _ -> finish(null) }
                view.post {
                    if (!closed && view.width > 0 && view.height > 0) {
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
        if (closed) return
        try {
            camera?.setOneShotPreviewCallback { bytes, _ ->
                if (closed) return@setOneShotPreviewCallback
                val code = bytes?.let { runCatching { readPairCode(it, width, height) }.getOrNull() }
                if (code != null) finish(code)
                else worker.postDelayed({ nextFrame(width, height) }, 120)
            }
        } catch (_: RuntimeException) {
            finish(null)
        }
    }

    private fun finish(code: String?) {
        release()
        view.post { if (!closed) found(code) }
    }

    private fun release() {
        val device = camera ?: return
        camera = null
        runCatching { device.stopPreview() }
        runCatching { device.release() }
    }

    override fun close() {
        closed = true
        worker.post {
            release()
            thread.quitSafely()
        }
    }
}
