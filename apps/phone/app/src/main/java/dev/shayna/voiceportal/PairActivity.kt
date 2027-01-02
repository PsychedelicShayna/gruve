package dev.shayna.voiceportal

import android.Manifest
import android.app.Activity
import android.content.SharedPreferences
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.graphics.SurfaceTexture
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.view.Gravity
import android.view.TextureView
import android.view.View
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.view.ViewGroup.LayoutParams.WRAP_CONTENT
import android.view.WindowManager
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.Toast
import dev.shayna.voiceportal.ui.KeyButton
import dev.shayna.voiceportal.ui.Look
import dev.shayna.voiceportal.ui.PairPanel
import dev.shayna.voiceportal.ui.Theme
import dev.shayna.voiceportal.ui.px
import kotlin.concurrent.thread

private const val STATE_REDEMPTION = "pair_redemption"

/** Retain the exchange across rotations without saving a QR, profile or camera frame in a Bundle. */
private class PairSession {
    var result: PairResult? = null
    var running = false
    var input = false
    var permissionPending = false
    var cameraError = false
    var notify: (() -> Unit)? = null
    private var client: PairingClient? = null

    fun redeem(text: String, prefs: SharedPreferences) {
        val offer = runCatching { PairingProtocol.parse(text) }.getOrNull()
        if (offer == null) {
            result = PairResult.INVALID_CODE
            notify?.invoke()
            return
        }
        val connection = PairingClient()
        client = connection
        running = true
        notify?.invoke()
        thread(name = "Portal pairing") {
            var withInput = false
            val outcome = try {
                connection.redeem(offer) { profile ->
                    withInput = profile.inputToken != null
                    savePair(prefs, profile)
                }
            } catch (_: Exception) {
                PairResult.INTERRUPTED
            }
            Handler(Looper.getMainLooper()).post {
                client = null
                running = false
                input = withInput
                result = outcome
                notify?.invoke()
            }
        }
    }

    fun cancel() {
        val connection = client ?: return
        if (connection.cancel()) thread(name = "Close pairing") { connection.close() }
    }
}

class PairActivity : Activity(), TextureView.SurfaceTextureListener {
    private lateinit var session: PairSession
    private lateinit var panel: PairPanel
    /** The frame around [preview]. A TextureView cannot have an edge of its own. */
    private lateinit var finder: FrameLayout
    private lateinit var preview: TextureView
    private lateinit var action: KeyButton
    private lateinit var back: KeyButton
    private var scanner: PairScanner? = null
    private var resumed = false
    private val saved get() = session.result == PairResult.SAVED || session.result == PairResult.SAVED_NO_ACK
    private fun allowed() = checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        setContentView(build())
        val retained = lastNonConfigurationInstance as? PairSession
        session = retained ?: PairSession()
        if (retained == null && state?.getBoolean(STATE_REDEMPTION) == true) {
            // A token may belong to the previous PC. Only a live session can confirm a save.
            Toast.makeText(this, "Pairing closed. Check your saved connection.", Toast.LENGTH_LONG).show()
            finish()
            return
        }
        session.notify = { render() }
        if (state == null && !allowed()) askCamera()
        render()
    }

    /** Words, camera and buttons above each other, or in landscape the camera beside the rest. */
    private fun build(): View {
        val landscape = resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE
        panel = PairPanel(this)
        preview = TextureView(this).apply { surfaceTextureListener = this@PairActivity }
        finder = FrameLayout(this).apply {
            background = Theme.surface(context, Theme.PAD, Theme.PANEL_LINE, Theme.RADIUS_DECK)
            clipToOutline = true
            addView(preview, FrameLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT))
        }
        action = KeyButton(this).apply { look = Look.PRIMARY; fireOnLift = true }
        back = KeyButton(this).apply { fireOnLift = true; onPress = ::leave }

        val words = ScrollView(this).apply {
            isFillViewport = true
            isVerticalScrollBarEnabled = false
            addView(FrameLayout(context).apply {
                addView(panel, FrameLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT, Gravity.CENTER_VERTICAL))
            }, FrameLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT))
        }
        val column = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            val gap = px(10f)
            addView(words, LinearLayout.LayoutParams(MATCH_PARENT, 0, 1f))
            if (!landscape) addView(finder, LinearLayout.LayoutParams(MATCH_PARENT, 0, 2f).apply { topMargin = gap })
            addView(action, LinearLayout.LayoutParams(MATCH_PARENT, px(Theme.TILE_HEIGHT)).apply { topMargin = gap })
            addView(back, LinearLayout.LayoutParams(MATCH_PARENT, px(Theme.KEY_HEIGHT)).apply { topMargin = gap })
        }
        return LinearLayout(this).apply {
            setBackgroundColor(Theme.SHELL)
            setPadding(px(16f), px(16f), px(16f), px(16f))
            if (landscape) addView(finder, LinearLayout.LayoutParams(0, MATCH_PARENT, 1f).apply { marginEnd = px(16f) })
            addView(column, LinearLayout.LayoutParams(0, MATCH_PARENT, 1f))
        }
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        // A background exchange can finish after Android takes this snapshot.
        if (session.running || saved) outState.putBoolean(STATE_REDEMPTION, true)
    }

    override fun onRetainNonConfigurationInstance(): Any = session

    override fun onResume() {
        super.onResume()
        resumed = true
        if (!isFinishing) render()
    }

    override fun onPause() {
        resumed = false
        stopCamera()
        super.onPause()
    }

    override fun onDestroy() {
        session.notify = null
        if (!isChangingConfigurations) session.cancel()
        super.onDestroy()
    }

    @Deprecated("Activity back handling")
    override fun onBackPressed() = leave()

    private fun leave() {
        stopCamera()
        if (session.running) {
            back.isEnabled = false
            session.cancel()
        } else {
            if (saved) setResult(RESULT_OK)
            finish()
        }
    }

    private fun askCamera() {
        session.permissionPending = true
        requestPermissions(arrayOf(Manifest.permission.CAMERA), 1)
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grants: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grants)
        session.permissionPending = false
        render()
    }

    private fun message(title: String, detail: String) = panel.say(title, detail)

    private fun render() {
        val result = session.result
        val scanning = result == null && !session.running && !session.cameraError && allowed()
        preview.keepScreenOn = scanning
        preview.visibility = if (scanning) View.VISIBLE else View.GONE
        finder.visibility = preview.visibility
        back.isEnabled = true
        back.visibility = if (saved) View.GONE else View.VISIBLE
        back.label = if (session.running || scanning) "Cancel" else "Back"
        action.visibility = if (session.running || scanning || session.permissionPending) View.GONE else View.VISIBLE
        action.label = if (saved) "Open controls" else "Scan again"
        action.onPress = {
            if (saved) leave()
            else {
                session.cameraError = false
                session.result = null
                if (!allowed()) askCamera()
                render()
            }
        }
        when {
            saved -> {
                val access = if (session.input) "Microphone and remote input set up." else "Microphone set up. Remote input is unavailable on this connection."
                val receipt = if (result == PairResult.SAVED_NO_ACK) " The PC may have missed confirmation." else ""
                val phoneId = getSharedPreferences("settings", MODE_PRIVATE).savedPhoneId()
                val label = phoneId?.let { getString(R.string.phone_paired, it) }.orEmpty()
                message("Paired with your PC", "$access Your mic is off.$receipt$label")
            }
            session.running -> message("Connecting…", "Checking the PC identity and saving your connection.")
            result == PairResult.UNREACHABLE -> message("Couldn’t reach the PC", "Check your network and the PC firewall. If the code expired, create a new one.")
            result == PairResult.IDENTITY -> message("PC identity not verified", "No code sent. Check the time on both devices and scan a fresh code from your PC.")
            result == PairResult.EXPIRED -> message("Code expired", getString(R.string.pair_expired_detail, getString(R.string.pair_command)))
            result == PairResult.USED -> message("Code already used", "Another device may have used this code. Check access on your PC before creating a new one.")
            result == PairResult.INVALID_CODE -> message("Code not recognized", getString(R.string.pair_invalid_detail, getString(R.string.pair_command)))
            result == PairResult.INVALID_REPLY -> message("Unexpected reply", "Check your GRUVE version and create a new code.")
            result == PairResult.SAVE_FAILED -> message("Couldn’t save the connection", "Stop streaming and check available storage. Then create a new code.")
            result == PairResult.CANCELLED -> message("Pairing cancelled", "No code sent.")
            result != null -> message("Pairing interrupted", "Check your saved connection. You may need a new code.")
            session.cameraError -> message("Camera unavailable", "Close other camera apps and try again, or go back to enter details manually.")
            !allowed() -> message("Camera access needed", "Allow camera access in Android app settings, or go back and enter details manually.")
            else -> {
                message("Scan the code", "Center the QR code of your PC in the picture. Keep all four corners in view.")
                startCamera()
            }
        }
    }

    private fun startCamera() {
        val texture = preview.surfaceTexture ?: return
        if (isFinishing || !resumed || scanner != null || !allowed() || preview.visibility != View.VISIBLE) return
        val reader = PairScanner(preview) { code ->
            stopCamera()
            if (code == null) {
                session.cameraError = true
                render()
            } else session.redeem(code, getSharedPreferences("settings", MODE_PRIVATE))
        }
        scanner = reader
        reader.start(texture, preview.display.rotation * 90)
    }

    private fun stopCamera() {
        scanner?.close()
        scanner = null
    }

    override fun onSurfaceTextureAvailable(surface: SurfaceTexture, width: Int, height: Int) = startCamera()
    override fun onSurfaceTextureSizeChanged(surface: SurfaceTexture, width: Int, height: Int) = Unit
    override fun onSurfaceTextureUpdated(surface: SurfaceTexture) = Unit
    override fun onSurfaceTextureDestroyed(surface: SurfaceTexture): Boolean {
        stopCamera()
        return true
    }
}
