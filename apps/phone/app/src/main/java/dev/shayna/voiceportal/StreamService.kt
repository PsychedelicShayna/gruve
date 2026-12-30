package dev.shayna.voiceportal

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.graphics.drawable.Icon
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import android.os.SystemClock

/**
 * The title and the sentence of the notification. [sources] are the names of what is captured, each
 * with its error if it has stopped.
 */
internal fun captureNotice(computer: String, muted: Boolean, sources: List<Pair<String, String?>>): Pair<String, String> {
    val failed = sources.filter { it.second != null }
    val errors = failed.joinToString(" ") { (name, error) -> "$name stopped: ${captureError(error!!, computer)}." }
    if (failed.size == sources.size) return "Microphone stopped" to "Nothing is sent. $errors"
    val sending = when {
        muted -> "$computer gets only silence."
        sources.size == 1 -> "Sending to $computer."
        failed.isEmpty() -> "Sending ${sources.size} sources to $computer."
        else -> "Sending ${sources.size - failed.size} of ${sources.size} sources to $computer."
    }
    return (if (muted) "Microphone muted" else "Microphone on") to listOf(sending, errors).filter(String::isNotEmpty).joinToString(" ")
}

/**
 * Hosts the Streamers as a microphone foreground service so capture continues
 * with the screen off. Holds a partial wake lock and a high-performance Wi-Fi
 * lock: without the latter, Wi-Fi power saving adds tens of ms of jitter.
 *
 * "All sources" runs one Streamer per entry of Streamer.SOURCES, SOURCES[i]
 * sent to basePort + i, with one receiver per port. A single chosen
 * source goes to basePort, as before.
 */
class StreamService : Service() {
    companion object {
        const val ACTION_START = "dev.shayna.voiceportal.START"
        const val ACTION_STOP = "dev.shayna.voiceportal.STOP"
        const val EXTRA_HOST = "host"
        const val EXTRA_PORT = "port"
        const val EXTRA_TOKEN = "token"
        const val EXTRA_PIN = "server_pin"
        /** Lifecycle starts preserve existing capture; deliberate START remains a restart. */
        const val EXTRA_AUTOMATIC = "automatic"
        /** Index into Streamer.SOURCES, or SOURCE_ALL. */
        const val EXTRA_SOURCE = "source"
        const val SOURCE_ALL = -1
        const val PREF_ACCESS_DENIED = "audio_access_denied"
        const val PREF_VOICE_ENABLED = "voice_enabled"
        private const val CHANNEL = "stream"
        private const val NOTIFICATION_ID = 1

        /** The live streamers, read by MainActivity for status; empty when idle. */
        @Volatile var streamers: List<Streamer> = emptyList()
            private set
    }

    private var wakeLock: PowerManager.WakeLock? = null
    private var wifiLock: WifiManager.WifiLock? = null
    private val handler = Handler(Looper.getMainLooper())
    private val statusTicker = object : Runnable {
        override fun run() {
            val list = streamers
            if (list.isEmpty()) return
            val base = list.first()
            if (base.access.denied) {
                stopDenied(list)
                return
            }
            if (base.access.beginProbe(SystemClock.elapsedRealtime())) probe(list)
            getSystemService(NotificationManager::class.java).notify(NOTIFICATION_ID, notification(list))
            handler.postDelayed(this, 2000)
        }
    }

    // Foreground health checks normally cover this. Keep one base-port check
    // during screen-off capture too, independent of the number of sources.
    private fun probe(capture: List<Streamer>) {
        val base = capture.first()
        Thread({
            val answer = Doctor.check(Doctor.Target(base.name, base.host, base.port, base.token, base.pin))
            handler.post {
                if (base !in streamers) return@post
                base.access.endProbe(answer.accessStatus, SystemClock.elapsedRealtime())
                if (base.access.denied) stopDenied(streamers)
            }
        }, "voiceportal-access").start()
    }

    private fun stopDenied(capture: List<Streamer>) {
        if (capture !== streamers) return
        handler.removeCallbacks(statusTicker)
        getSharedPreferences("settings", MODE_PRIVATE).edit()
            .putBoolean(PREF_VOICE_ENABLED, false)
            .putBoolean(PREF_ACCESS_DENIED, true)
            .apply()
        stopSelf()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_START -> start(intent, (flags and START_FLAG_REDELIVERY) != 0)
            ACTION_STOP -> {
                getSharedPreferences("settings", MODE_PRIVATE).edit().putBoolean(PREF_VOICE_ENABLED, false).apply()
                stopSelf()
                return START_NOT_STICKY
            }
        }
        return if (streamers.isNotEmpty()) START_REDELIVER_INTENT else START_NOT_STICKY
    }

    private fun start(intent: Intent, redelivered: Boolean) {
        val automatic = intent.getBooleanExtra(EXTRA_AUTOMATIC, false) || redelivered
        if (automatic && streamers.isNotEmpty()) return
        val prefs = getSharedPreferences("settings", MODE_PRIVATE)
        if ((automatic && !prefs.getBoolean(PREF_VOICE_ENABLED, true)) ||
            checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            stopSelf()
            return
        }
        val host = intent.getStringExtra(EXTRA_HOST)
        if (host.isNullOrBlank()) {
            stopSelf()
            return
        }
        val basePort = intent.getIntExtra(EXTRA_PORT, 47225)
        val token = intent.getStringExtra(EXTRA_TOKEN) ?: ""
        val pin = intent.getStringExtra(EXTRA_PIN) ?: ""
        val old = streamers
        val samePC = old.firstOrNull()?.let { it.host == host && it.token == token && it.pin == pin && it.port == basePort } == true
        val existing = if (samePC) old.associateBy { it.sourceId } else emptyMap()
        val mapping = routes(selectedSources(prefs), existing.mapValues { it.value.port - basePort })
        if (basePort + mapping.values.max() > 65535) return
        val list = mapping.map { (id, offset) ->
            existing[id]?.also { it.routeTo(basePort + offset) } ?: Streamer(
                host, basePort + offset, token, pin, Streamer.SOURCES[id].second, Streamer.SOURCES[id].first
            ).apply { muted = prefs.getBoolean("muted", false) }
        }
        if (samePC) {
            streamers = list
            old.filterNot { it in list }.forEach { removed -> Thread { removed.stop() }.start() }
            list.filterNot { it in old }.forEach { it.start() }
            return
        }
        if (!automatic) prefs.edit().putBoolean(PREF_VOICE_ENABLED, true).remove(PREF_ACCESS_DENIED).apply()
        handler.removeCallbacks(statusTicker)
        streamers.forEach { it.stop() }
        wifiLock?.takeIf { it.isHeld }?.release()
        wakeLock?.takeIf { it.isHeld }?.release()

        val nm = getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(NotificationChannel(CHANNEL, "Microphone", NotificationManager.IMPORTANCE_LOW))
        val notification = notification(list)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(NOTIFICATION_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE)
        } else {
            startForeground(NOTIFICATION_ID, notification)
        }

        val pm = getSystemService(Context.POWER_SERVICE) as PowerManager
        wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "voiceportal:capture").also { it.acquire() }
        val wm = applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
        wifiLock = wm.createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "voiceportal:wifi").also { it.acquire() }

        streamers = list
        list.forEach { it.start() }
        // Sources open on their own threads; refresh the notification so a
        // source that failed to open shows up in it, not only in the app.
        handler.postDelayed(statusTicker, 1000)
    }

    private fun notification(list: List<Streamer>): Notification {
        val open = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE,
        )
        val prefs = getSharedPreferences("settings", MODE_PRIVATE)
        val (title, text) = captureNotice(
            Computers(prefs).current.ifBlank { list[0].host }, prefs.getBoolean("muted", false), list.map { it.label.substringBefore(" (") to it.error })
        // Reading the clipboard needs a focused activity, so the action opens an invisible one.
        val paste = PendingIntent.getActivity(
            this, 1, Intent(this, ClipboardSendActivity::class.java), PendingIntent.FLAG_IMMUTABLE,
        )
        val pasteAction = Notification.Action.Builder(
            Icon.createWithResource(this, android.R.drawable.ic_menu_edit), getString(R.string.paste_to_pc), paste,
        ).build()
        return Notification.Builder(this, CHANNEL)
            .setContentTitle(title)
            .setContentText(text)
            .setStyle(Notification.BigTextStyle().bigText(text))
            .setSmallIcon(android.R.drawable.ic_btn_speak_now)
            .setContentIntent(open)
            .addAction(pasteAction)
            .setOngoing(true)
            .build()
    }

    override fun onDestroy() {
        handler.removeCallbacks(statusTicker)
        streamers.forEach { it.stop() }
        streamers = emptyList()
        wifiLock?.takeIf { it.isHeld }?.release()
        wakeLock?.takeIf { it.isHeld }?.release()
        super.onDestroy()
    }
}
