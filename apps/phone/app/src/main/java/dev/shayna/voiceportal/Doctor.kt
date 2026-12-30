package dev.shayna.voiceportal

import org.json.JSONObject
import java.io.DataInputStream
import java.security.cert.CertificateException
import javax.net.ssl.SSLException
import javax.net.ssl.SSLPeerUnverifiedException

object Doctor {
    data class Target(val name: String, val host: String, val port: Int, val token: String, val pin: String, val udpPort: Int = 0, val sequence: Int? = null, val captureError: String? = null)

    /** What the PC reports beyond audio; null when the health reply never arrived. [actions] are the names it accepts for host actions. */
    data class Pc(val sourceName: String, val inputEnabled: Boolean, val clipboardEnabled: Boolean, val inputError: String?,
        val actions: List<String> = emptyList())

    /** Packets since the receiver started. [noConsumer] are the ones that no app wanted to read. */
    data class Counts(val received: Long, val written: Long, val dropped: Long, val late: Long, val rejected: Long, val noConsumer: Long) {
        operator fun minus(start: Counts) = Counts(received - start.received, written - start.written,
            dropped - start.dropped, late - start.late, rejected - start.rejected, noConsumer - start.noConsumer)
    }

    /** Why there is no usable answer. */
    enum class Failure {
        UNREACHABLE,
        /** Something answered that is not the paired computer, or the saved identity is unusable. */
        IDENTITY,
        /** It is the paired computer and it does not know this token. */
        REJECTED,
        /** It is the paired computer, and its health checks are switched off. */
        HEALTH_OFF,
        OTHER,
    }

    /** [reachable] is true once something answered the TCP port; [pc] is set only for a full health reply. */
    data class Result(val name: String, val port: Int, val detail: String, val receiving: Boolean, val reachable: Boolean, val pc: Pc?, val output: PcOutput? = null, val audioHealthy: Boolean? = null, val accessStatus: Int? = null,
        /** Whether an app reads the virtual microphone. Null if nothing arrived that could show it. */
        val reader: Boolean? = null, val counts: Counts? = null, val failure: Failure? = null, val audioError: String? = null,
        /** The PC gets sound that it cannot attribute to this phone, most likely from another one. */
        val otherSender: Boolean = false)

    internal fun pc(root: JSONObject): Pc {
        val input = root.optJSONObject("input")
        val actions = input?.optJSONArray("actions")
        return Pc(
            root.getJSONObject("audio").getString("source_name"),
            input?.optBoolean("enabled") ?: false,
            root.optJSONObject("clipboard")?.optBoolean("enabled") ?: false,
            input?.optJSONObject("last_error")?.optString("message"),
            List(actions?.length() ?: 0) { actions!!.optString(it) }.filter { it.isNotEmpty() },
        )
    }

    /** The receiver sends the counters as text, because they can be larger than a JSON number. */
    internal fun counts(audio: JSONObject): Counts {
        fun count(name: String) = audio.optString(name).toULongOrNull()?.toLong() ?: 0
        return Counts(count("received_total"), count("written_total"), count("dropped_total"), count("late_total"),
            count("rejected_total"), count("no_consumer_frames"))
    }

    /**
     * Each packet is either wanted by an app, and then written or dropped, or counted as having no
     * consumer. So what moved between two answers tells whether someone reads.
     */
    internal fun reader(first: Counts, second: Counts, output: String): Boolean? {
        val wanted = second.written > first.written || second.dropped > first.dropped
        val unwanted = second.noConsumer > first.noConsumer
        return if (wanted) !unwanted || output != "no_consumer" else if (unwanted || output == "no_consumer") false else null
    }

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
                pc = pc(root)
                return root.getJSONObject("audio")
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
                output == PcOutput.FLOWING -> "PC receiving · writing to virtual mic"
                receiving -> "Receiving this phone · output unconfirmed"
                a.optInt("accepted_recent") > 0 && !a.optBoolean("peer_matches") -> "Audio present; cannot attribute to this phone"
                a.optInt("accepted_recent") > 0 -> "Audio present; reference packet not proved / no new packets"
                else -> "Daemon ready; no recent accepted audio"
            }
            val levels = a.optJSONObject("levels")?.let { "\nPC peak %.1f dBFS / RMS %.1f dBFS".format(it.getDouble("peak_dbfs"), it.getDouble("rms_dbfs")) } ?: ""
            val error = a.optJSONObject("last_error")?.let { "\nLast ${it.optString("component")} error: ${it.optString("message")} (${it.optLong("age_ms")} ms ago)" } ?: ""
            val counts = counts(a)
            val age = if (a.isNull("last_packet_age_ms")) "never" else "${a.getLong("last_packet_age_ms")} ms ago"
            Result(t.name, t.port, "$local$title\n${t.host}:${t.port} · ${a.getString("source_name")}\nToken accepted · ${a.getString("output")}\n${a.optInt("accepted_recent")} packets / 2s · last $age\nReceived ${a.getString("received_total")} · written ${a.getString("written_total")} · dropped ${a.getString("dropped_total")} · late ${a.getString("late_total")} · rejected ${counts.rejected}$levels$error", receiving, true, pc, output, !problem, accessStatus,
                if (receiving) reader(counts(first), counts, a.getString("output")) else null, counts, null, a.optJSONObject("last_error")?.optString("message"),
                t.sequence != null && a.optInt("accepted_recent") > 0 && !a.optBoolean("peer_matches"))
        } catch (e: Exception) {
            val tls = e is SSLException && e !is SSLPeerUnverifiedException
            val layer = when {
                e is SSLPeerUnverifiedException -> "Secure setup invalid: "
                tls -> "TLS server identity/handshake failed; no insecure fallback: "
                connected -> "Pinned server reachable; "
                else -> "Cannot reach ${t.host}:${t.port}; check address, VPN/route, firewall and daemon. "
            }
            val identity = generateSequence<Throwable>(e) { it.cause }.take(8).any { it is CertificateException || it is SSLPeerUnverifiedException }
            val failure = when {
                identity -> Failure.IDENTITY
                accessStatus == 2 -> Failure.REJECTED
                accessStatus == 3 -> Failure.HEALTH_OFF
                connected || tls -> Failure.OTHER
                else -> Failure.UNREACHABLE
            }
            Result(t.name, t.port, layer + (e.message ?: e.javaClass.simpleName), false, connected || tls, pc, accessStatus = accessStatus, failure = failure)
        }
    }
}
