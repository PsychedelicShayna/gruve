package dev.shayna.sensorportal

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.widget.Button
import android.widget.EditText
import android.widget.TextView
import android.widget.Toast

class MainActivity : Activity() {
    private lateinit var host: EditText
    private lateinit var port: EditText
    private lateinit var toggle: Button
    private lateinit var status: TextView

    private val prefs by lazy { getSharedPreferences("settings", MODE_PRIVATE) }
    private val handler = Handler(Looper.getMainLooper())
    private val refresh = object : Runnable {
        override fun run() {
            render()
            handler.postDelayed(this, 500)
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_main)
        host = findViewById(R.id.host)
        port = findViewById(R.id.port)
        toggle = findViewById(R.id.toggle)
        status = findViewById(R.id.status)

        host.setText(prefs.getString("host", ""))
        port.setText(prefs.getInt("port", 47226).toString())

        toggle.setOnClickListener { if (SensorService.collector == null) start() else stop() }
    }

    override fun onResume() {
        super.onResume()
        handler.post(refresh)
    }

    override fun onPause() {
        handler.removeCallbacks(refresh)
        super.onPause()
    }

    private fun start() {
        val wanted = listOf(
            Manifest.permission.ACCESS_FINE_LOCATION,
            Manifest.permission.ACTIVITY_RECOGNITION,
            Manifest.permission.POST_NOTIFICATIONS,
            Manifest.permission.READ_PHONE_STATE,
        )
        val missing = wanted.filter { checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED }
        if (missing.isNotEmpty()) {
            requestPermissions(missing.toTypedArray(), 1)
            return
        }
        launch()
    }

    private fun launch() {
        val portNum = port.text.toString().toIntOrNull()
        if (host.text.isBlank() || portNum == null || portNum !in 1..65535) {
            Toast.makeText(this, R.string.bad_address, Toast.LENGTH_SHORT).show()
            return
        }
        prefs.edit().putString("host", host.text.toString().trim()).putInt("port", portNum).apply()
        startForegroundService(
            Intent(this, SensorService::class.java)
                .setAction(SensorService.ACTION_START)
                .putExtra(SensorService.EXTRA_HOST, host.text.toString().trim())
                .putExtra(SensorService.EXTRA_PORT, portNum),
        )
        render()
    }

    private fun stop() {
        startService(Intent(this, SensorService::class.java).setAction(SensorService.ACTION_STOP))
        render()
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<String>, grantResults: IntArray) {
        // Run with whatever was granted; location is the only hard requirement.
        if (checkSelfPermission(Manifest.permission.ACCESS_FINE_LOCATION) == PackageManager.PERMISSION_GRANTED) {
            launch()
        } else {
            Toast.makeText(this, R.string.need_location, Toast.LENGTH_LONG).show()
        }
    }

    private fun render() {
        val c = SensorService.collector
        val running = c != null
        toggle.setText(if (running) R.string.stop else R.string.start)
        host.isEnabled = !running
        port.isEnabled = !running
        status.text = if (c == null) {
            getString(R.string.idle)
        } else {
            val s = c.sender
            "${if (s.connected) "connected" else "DISCONNECTED"} (connects ${s.connects})\n" +
                "sensors ${c.sensorCount}  events ${c.events.get()}\n" +
                "sent ${s.sent.get()}  queued ${s.queued}  dropped ${s.dropped.get()}\n" +
                "location: ${c.locationStatus}" +
                (s.lastError?.let { "\nerror: $it" } ?: "")
        }
    }
}
