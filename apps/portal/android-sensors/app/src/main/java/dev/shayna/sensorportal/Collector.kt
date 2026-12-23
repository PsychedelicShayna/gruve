package dev.shayna.sensorportal

import android.content.Context
import android.hardware.Sensor
import android.hardware.SensorEvent
import android.hardware.SensorEventListener
import android.hardware.SensorManager
import android.hardware.TriggerEvent
import android.hardware.TriggerEventListener
import android.location.GnssStatus
import android.location.Location
import android.location.LocationListener
import android.location.LocationManager
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.HandlerThread
import android.os.Process
import android.os.SystemClock
import android.telephony.TelephonyManager
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong

/**
 * Registers every sensor at the fastest rate, plus location providers, GNSS
 * status, Wi-Fi and cell info, and pushes everything into a [Sender].
 */
class Collector(private val ctx: Context, host: String, port: Int) {
    val sender = Sender(host, port)
    val events = AtomicLong()
    val perType = ConcurrentHashMap<String, AtomicLong>()
    @Volatile var sensorCount = 0
        private set
    @Volatile var locationStatus = "waiting for first fix"
        private set

    private val sensorThread = HandlerThread("sensors", Process.THREAD_PRIORITY_URGENT_DISPLAY)
    private val auxThread = HandlerThread("aux")
    private lateinit var sensorHandler: Handler
    private lateinit var auxHandler: Handler

    private val sm = ctx.getSystemService(Context.SENSOR_SERVICE) as SensorManager
    private val lm = ctx.getSystemService(Context.LOCATION_SERVICE) as LocationManager
    private val wm = ctx.applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
    private val tm = ctx.getSystemService(Context.TELEPHONY_SERVICE) as TelephonyManager

    private val names = ConcurrentHashMap<Sensor, String>()
    private val triggerListeners = ConcurrentHashMap<Sensor, TriggerEventListener>()
    @Volatile private var running = false
    private var lastScanStamp = 0L
    private var ticks = 0
    private val lastLog = HashMap<String, Long>()

    private fun count(type: String) {
        events.incrementAndGet()
        perType.getOrPut(type) { AtomicLong() }.incrementAndGet()
    }

    private fun send(type: String, bytes: ByteArray) {
        count(type)
        sender.add(bytes)
    }

    /** Diagnostic line, same wire format; rate-limited per message to once a minute. */
    private fun log(msg: String) {
        val now = SystemClock.elapsedRealtime()
        synchronized(lastLog) {
            val prev = lastLog[msg]
            if (prev != null && now - prev < 60_000) return
            lastLog[msg] = now
        }
        send("log", Wire.generic("log", SystemClock.elapsedRealtimeNanos(), DoubleArray(0), 0, Wire.quote(msg)))
    }

    fun start() {
        running = true
        sender.start()
        sensorThread.start()
        auxThread.start()
        sensorHandler = Handler(sensorThread.looper)
        auxHandler = Handler(auxThread.looper)
        sensorHandler.post { registerSensors() }
        auxHandler.post { registerLocation() }
        auxHandler.post(tick)
    }

    fun stop() {
        running = false
        try { sm.unregisterListener(sensorListener) } catch (_: Throwable) {}
        for ((s, l) in triggerListeners) try { sm.cancelTriggerSensor(l, s) } catch (_: Throwable) {}
        try { lm.removeUpdates(locationListener) } catch (_: Throwable) {}
        try { lm.unregisterGnssStatusCallback(gnssCallback) } catch (_: Throwable) {}
        auxHandler.removeCallbacksAndMessages(null)
        sensorThread.quitSafely()
        auxThread.quitSafely()
        sender.stop()
    }

    // ---- motion / environment sensors -------------------------------------------------

    private val sensorListener = object : SensorEventListener {
        override fun onSensorChanged(e: SensorEvent) {
            val type = names[e.sensor] ?: e.sensor.stringType ?: "type${e.sensor.type}"
            send(type, Wire.sensor(type, e.timestamp, e.values, e.accuracy))
        }

        override fun onAccuracyChanged(s: Sensor, accuracy: Int) {
            val type = (names[s] ?: s.stringType ?: "type${s.type}") + ".accuracy"
            send(type, Wire.generic(type, SystemClock.elapsedRealtimeNanos(), DoubleArray(0), accuracy, null))
        }
    }

    private fun registerSensors() {
        val all = sm.getSensorList(Sensor.TYPE_ALL)
        val used = HashMap<String, Int>()
        var ok = 0
        for (s in all) {
            var base = (s.stringType ?: "type${s.type}").removePrefix("android.sensor.")
            if (s.isWakeUpSensor) base += "_wu"
            val n = used.merge(base, 1, Int::plus)!!
            val name = if (n > 1) "$base#$n" else base
            names[s] = name

            val info = "{\"name\":${Wire.quote(s.name)},\"vendor\":${Wire.quote(s.vendor)}," +
                "\"stringType\":${Wire.quote(s.stringType)},\"type\":${s.type},\"id\":${s.id}," +
                "\"maxRange\":${s.maximumRange},\"resolution\":${s.resolution},\"power\":${s.power}," +
                "\"minDelayUs\":${s.minDelay},\"maxDelayUs\":${s.maxDelay},\"fifoMax\":${s.fifoMaxEventCount}," +
                "\"reportingMode\":${s.reportingMode},\"wakeUp\":${s.isWakeUpSensor},\"dynamic\":${s.isDynamicSensor}}"
            sender.add(Wire.generic("sensor_info", SystemClock.elapsedRealtimeNanos(), DoubleArray(0), 0,
                "{\"key\":${Wire.quote(name)},\"info\":$info}"))

            try {
                if (s.reportingMode == Sensor.REPORTING_MODE_ONE_SHOT) {
                    val l = object : TriggerEventListener() {
                        override fun onTrigger(e: TriggerEvent) {
                            send(name, Wire.sensor(name, e.timestamp, e.values, 0))
                            if (running) try { sm.requestTriggerSensor(this, e.sensor) } catch (_: Throwable) {}
                        }
                    }
                    triggerListeners[s] = l
                    if (sm.requestTriggerSensor(l, s)) ok++ else log("requestTriggerSensor failed: $name")
                } else if (sm.registerListener(sensorListener, s, SensorManager.SENSOR_DELAY_FASTEST, 0, sensorHandler)) {
                    ok++
                } else {
                    log("registerListener failed: $name")
                }
            } catch (t: Throwable) {
                log("register $name: ${t.javaClass.simpleName}: ${t.message}")
            }
        }
        sensorCount = ok
        log("registered $ok of ${all.size} sensors")
    }

    // ---- location -------------------------------------------------------------------

    private val locationListener = object : LocationListener {
        override fun onLocationChanged(l: Location) {
            val type = "location_" + (l.provider ?: "unknown")
            val v = doubleArrayOf(
                l.latitude, l.longitude,
                if (l.hasAltitude()) l.altitude else Double.NaN,
                if (l.hasAccuracy()) l.accuracy.toDouble() else Double.NaN,
                if (l.hasSpeed()) l.speed.toDouble() else Double.NaN,
                if (l.hasBearing()) l.bearing.toDouble() else Double.NaN,
                if (Build.VERSION.SDK_INT >= 26 && l.hasVerticalAccuracy()) l.verticalAccuracyMeters.toDouble() else Double.NaN,
                if (Build.VERSION.SDK_INT >= 26 && l.hasSpeedAccuracy()) l.speedAccuracyMetersPerSecond.toDouble() else Double.NaN,
                if (Build.VERSION.SDK_INT >= 26 && l.hasBearingAccuracy()) l.bearingAccuracyDegrees.toDouble() else Double.NaN,
                l.time.toDouble(),
            )
            send(type, Wire.generic(type, l.elapsedRealtimeNanos, v, 0, null))
            locationStatus = "$type ${"%.5f".format(l.latitude)},${"%.5f".format(l.longitude)} ±${l.accuracy}m"
        }

        @Deprecated("Deprecated in Java")
        override fun onStatusChanged(provider: String?, status: Int, extras: Bundle?) {}
        override fun onProviderEnabled(provider: String) { log("provider enabled: $provider") }
        override fun onProviderDisabled(provider: String) { log("provider disabled: $provider") }
    }

    private val gnssCallback = object : GnssStatus.Callback() {
        override fun onSatelliteStatusChanged(status: GnssStatus) {
            var used = 0
            var cn0 = 0.0
            for (i in 0 until status.satelliteCount) {
                if (status.usedInFix(i)) {
                    used++
                    cn0 += status.getCn0DbHz(i)
                }
            }
            val v = doubleArrayOf(status.satelliteCount.toDouble(), used.toDouble(), if (used > 0) cn0 / used else Double.NaN)
            send("gnss_status", Wire.generic("gnss_status", SystemClock.elapsedRealtimeNanos(), v, 0, null))
        }

        override fun onFirstFix(ttffMillis: Int) {
            send("gnss_status", Wire.generic("gnss_first_fix", SystemClock.elapsedRealtimeNanos(), doubleArrayOf(ttffMillis.toDouble()), 0, null))
        }
    }

    private fun registerLocation() {
        val providers = lm.allProviders
        for (p in listOf(LocationManager.GPS_PROVIDER, LocationManager.NETWORK_PROVIDER, "fused", LocationManager.PASSIVE_PROVIDER)) {
            if (p !in providers) continue
            try {
                lm.requestLocationUpdates(p, 0L, 0f, locationListener, auxThread.looper)
            } catch (t: Throwable) {
                log("location $p: ${t.javaClass.simpleName}: ${t.message}")
            }
        }
        try {
            lm.registerGnssStatusCallback(gnssCallback, auxHandler)
        } catch (t: Throwable) {
            log("gnss status: ${t.javaClass.simpleName}: ${t.message}")
        }
    }

    // ---- 1 Hz: Wi-Fi + cell ---------------------------------------------------------------

    private val tick = object : Runnable {
        override fun run() {
            if (!running) return
            try { wifi() } catch (t: Throwable) { log("wifi: ${t.javaClass.simpleName}: ${t.message}") }
            try { cells() } catch (t: Throwable) { log("cell: ${t.javaClass.simpleName}: ${t.message}") }
            ticks++
            auxHandler.postDelayed(this, 1000)
        }
    }

    @Suppress("DEPRECATION")
    private fun wifi() {
        val ts = SystemClock.elapsedRealtimeNanos()
        val ci = wm.connectionInfo
        if (ci != null) {
            val v = doubleArrayOf(
                ci.rssi.toDouble(), ci.linkSpeed.toDouble(), ci.frequency.toDouble(),
                if (Build.VERSION.SDK_INT >= 29) ci.txLinkSpeedMbps.toDouble() else Double.NaN,
                if (Build.VERSION.SDK_INT >= 29) ci.rxLinkSpeedMbps.toDouble() else Double.NaN,
            )
            send("wifi", Wire.generic("wifi", ts, v, 0,
                "{\"ssid\":${Wire.quote(ci.ssid)},\"bssid\":${Wire.quote(ci.bssid)}}"))
        }
        if (ticks % 30 == 0) try { wm.startScan() } catch (_: Throwable) {}
        val results = wm.scanResults
        val stamp = results.maxOfOrNull { it.timestamp } ?: 0L
        if (stamp != lastScanStamp) {
            lastScanStamp = stamp
            val sb = StringBuilder("[")
            for ((i, r) in results.withIndex()) {
                if (i > 0) sb.append(',')
                sb.append("{\"b\":").append(Wire.quote(r.BSSID))
                    .append(",\"s\":").append(Wire.quote(r.SSID))
                    .append(",\"r\":").append(r.level)
                    .append(",\"f\":").append(r.frequency).append('}')
            }
            sb.append(']')
            send("wifi_scan", Wire.generic("wifi_scan", stamp * 1000, doubleArrayOf(results.size.toDouble()), 0, sb.toString()))
        }
    }

    private fun cells() {
        if (Build.VERSION.SDK_INT < 30) return
        val infos = tm.allCellInfo ?: return
        val ts = SystemClock.elapsedRealtimeNanos()
        for (c in infos) {
            val ss = c.cellSignalStrength
            val v = doubleArrayOf(ss.dbm.toDouble(), ss.level.toDouble(), ss.asuLevel.toDouble())
            send("cell", Wire.generic("cell", ts, v, 0,
                "{\"reg\":${c.isRegistered},\"id\":${Wire.quote(c.cellIdentity.toString())}}"))
        }
    }
}
