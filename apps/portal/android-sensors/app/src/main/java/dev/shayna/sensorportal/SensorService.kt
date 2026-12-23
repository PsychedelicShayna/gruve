package dev.shayna.sensorportal

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.wifi.WifiManager
import android.os.IBinder
import android.os.PowerManager

/** Foreground service (type location) hosting the [Collector]. */
class SensorService : Service() {
    companion object {
        const val ACTION_START = "dev.shayna.sensorportal.START"
        const val ACTION_STOP = "dev.shayna.sensorportal.STOP"
        const val EXTRA_HOST = "host"
        const val EXTRA_PORT = "port"
        private const val CHANNEL = "sensors"
        private const val NOTIFICATION_ID = 1

        @Volatile var collector: Collector? = null
            private set
    }

    private var wakeLock: PowerManager.WakeLock? = null
    private var wifiLock: WifiManager.WifiLock? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            stopSelf()
            return START_NOT_STICKY
        }
        // A null intent means the system restarted us after a kill: reuse saved settings.
        val prefs = getSharedPreferences("settings", MODE_PRIVATE)
        val host = intent?.getStringExtra(EXTRA_HOST) ?: prefs.getString("host", null)
        val port = intent?.getIntExtra(EXTRA_PORT, 0)?.takeIf { it > 0 } ?: prefs.getInt("port", 47226)
        if (host.isNullOrBlank()) {
            stopSelf()
            return START_NOT_STICKY
        }
        start(host, port)
        return START_STICKY
    }

    private fun start(host: String, port: Int) {
        collector?.stop()
        val nm = getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(NotificationChannel(CHANNEL, "Logging", NotificationManager.IMPORTANCE_LOW))
        val open = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE,
        )
        val notification = Notification.Builder(this, CHANNEL)
            .setContentTitle("Sensor Portal")
            .setContentText("Logging sensors to $host:$port")
            .setSmallIcon(android.R.drawable.ic_menu_compass)
            .setContentIntent(open)
            .setOngoing(true)
            .build()
        startForeground(NOTIFICATION_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_LOCATION)

        if (wakeLock?.isHeld != true) {
            val pm = getSystemService(Context.POWER_SERVICE) as PowerManager
            wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "sensorportal:log").also { it.acquire() }
        }
        if (wifiLock?.isHeld != true) {
            val wm = applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
            wifiLock = wm.createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "sensorportal:wifi").also { it.acquire() }
        }

        collector = Collector(this, host, port).also { it.start() }
    }

    override fun onDestroy() {
        collector?.stop()
        collector = null
        wifiLock?.takeIf { it.isHeld }?.release()
        wakeLock?.takeIf { it.isHeld }?.release()
        super.onDestroy()
    }
}
