package dev.shayna.voiceportal

import org.json.JSONObject
import java.io.DataInputStream
import javax.net.ssl.SSLException
import javax.net.ssl.SSLPeerUnverifiedException

object Doctor {
    data class Target(val name: String, val host: String, val port: Int, val token: String, val pin: String, val udpPort: Int = 0, val sequence: Int? = null, val captureError: String? = null)

    /** What the PC reports beyond audio; null when the health reply never arrived. */
    data class Pc(val sourceName: String, val inputEnabled: Boolean, val clipboardEnabled: Boolean, val inputError: String?)

    /** [reachable] is true once something answered the TCP port; [pc] is set only for a full health reply. */
    data class Result(val name: String, val port: Int, val detail: String, val receiving: Boolean, val reachable: Boolean, val pc: Pc?, val output: PcOutput? = null, val audioHealthy: Boolean? = null, val accessStatus: Int? = null)

    fun check(t: Target): Result {
        var accessStatus: Int? = null
        var connected = false
        var pc: Pc? = null
        fun probe(): JSONObject {
            connected = false
            PinnedTls.connect(t.host, t.port, t.pin, 2000, 2000).use { s ->
                connected = true
                PortalProtocol.send(s.getOutputStream(), PortalProtocol.HEALTH, t.token, PortalProtocol.health(t.udpPort, t.sequence))
                val reply = PortalProtocol.reply(DataInputStream(s.getInputStream()), PortalProtocol.HEALTH)
                accessStatus = reply.status
                if (reply.status != 0) error(when (reply.status) { 2 -> "Daemon reachable; token rejected"; 3 -> "Daemon reachable; health disabled"; else -> "Daemon reachable; health status ${reply.status}: ${reply.json}" })
                val root = JSONObject(reply.json)
                val audio = root.getJSONObject("audio")
                val input = root.optJSONObject("input")
                pc = Pc(
                    audio.getString("source_name"),
                    input?.optBoolean("enabled") ?: false,
                    root.optJSONObject("clipboard")?.optBoolean("enabled") ?: false,
                    input?.optJSONObject("last_error")?.optString("message"),
                )
                return audio
            }
        }
        return try {
            val first = probe()
            val a = if (t.sequence != null) { Thread.sleep(500); probe() } else first
            val local = t.captureError?.let { "Stream failed: $it\n" } ?: ""
            val problem = a.getString("udp") != "listening" || a.getString("receive_loop") != "running" || a.getString("output") in setOf("disabled", "failed")
            val receiving = !problem && t.captureError == null && t.sequence != null && a.optBoolean("peer_matches") && a.optBoolean("sequence_seen") && a.optInt("accepted_recent") > 0 && a.optLong("last_packet_age_ms", Long.MAX_VALUE) < 2000 && a.getString("received_total").toULong() > first.getString("received_total").toULong()
            val output = if (!receiving) null else PcOutput.from(
                a.getString("output"),
                a.getString("written_total").toULong() > first.getString("written_total").toULong(),
            )
            val title = when {
                problem -> "Daemon reachable; audio unhealthy"
                t.captureError != null -> "Daemon ready · stream failed"
                t.sequence == null -> "Daemon ready; audio not being sent"
                output == PcOutput.WAITING -> "Receiving this phone · no app listening"
                output == PcOutput.BLOCKED -> "Receiving this phone · output falling behind"
                output == PcOutput.FLOWING -> "Receiving this phone · PC audio flowing"
                receiving -> "Receiving this phone · output unconfirmed"
                a.optInt("accepted_recent") > 0 && !a.optBoolean("peer_matches") -> "Audio present; cannot attribute to this phone"
                a.optInt("accepted_recent") > 0 -> "Audio present; reference packet not proved / no new packets"
                else -> "Daemon ready; no recent accepted audio"
            }
            val levels = a.optJSONObject("levels")?.let { "\nPC peak %.1f dBFS / RMS %.1f dBFS".format(it.getDouble("peak_dbfs"), it.getDouble("rms_dbfs")) } ?: ""
            val error = a.optJSONObject("last_error")?.let { "\nLast ${it.optString("component")} error: ${it.optString("message")} (${it.optLong("age_ms")} ms ago)" } ?: ""
            val age = if (a.isNull("last_packet_age_ms")) "never" else "${a.getLong("last_packet_age_ms")} ms ago"
            Result(t.name, t.port, "$local$title\n${t.host}:${t.port} · ${a.getString("source_name")}\nToken accepted · ${a.getString("output")}\n${a.optInt("accepted_recent")} packets / 2s · last $age\nReceived ${a.getString("received_total")} · written ${a.getString("written_total")} · dropped ${a.getString("dropped_total")} · late ${a.getString("late_total")}$levels$error", receiving, true, pc, output, !problem, accessStatus)
        } catch (e: Exception) {
            val tls = e is SSLException && e !is SSLPeerUnverifiedException
            val layer = when {
                e is SSLPeerUnverifiedException -> "Secure setup invalid: "
                tls -> "TLS server identity/handshake failed; no insecure fallback: "
                connected -> "Pinned server reachable; "
                else -> "Cannot reach ${t.host}:${t.port}; check address, VPN/route, firewall and daemon. "
            }
            Result(t.name, t.port, layer + (e.message ?: e.javaClass.simpleName), false, connected || tls, pc, accessStatus = accessStatus)
        }
    }
}
