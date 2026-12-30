package dev.shayna.voiceportal

import android.content.SharedPreferences
import android.os.Handler
import android.os.Looper
import android.os.SystemClock

/** What [Remote] tells the screen. All calls arrive on the main thread. */
interface RemoteHooks {
    /** [Remote.state] or the modifiers changed. */
    fun onRemoteChanged()
    /** One short sentence for the user: why nothing was sent, or what is wrong with a binding. */
    fun onRemoteMessage(text: String)
    /** A binding asks for something on the phone itself. */
    fun onPhoneAction(action: PhoneAction)
}

enum class Link {
    /** No input address, port or token is saved. */
    NOT_SET_UP,
    /** The input fields are there, but not the pin that identifies the computer. */
    NO_PIN,
    /** Set up, and [Remote.connect] was not called. */
    OFF,
    CONNECTING,
    /** The last attempt failed. It goes on trying by itself. */
    FAILED,
    LINKED,
}

/** [text] says it in words, for after the name: "linked", "connecting…", or what is wrong. */
data class LinkState(val link: Link, val computer: String, val text: String)

/**
 * The phone as trackpad and keyboard of one computer: the connection, the pointer, the bindings and
 * the modifiers. Knows no views. Everything here runs on the main thread.
 *
 * Call [connect] when the screen becomes visible and [disconnect] when it goes away. To keep the
 * connection over a rotation, call [settle] instead, hand this object to the next activity and set
 * [hooks] there. It holds nothing of the old one.
 *
 * [prefs] are the saved connection fields and the pointer speed. [library] resolves presets.
 */
class Remote(
    private val prefs: SharedPreferences,
    private val library: BindingLibrary,
    var hooks: RemoteHooks? = null,
) {
    private val handler = Handler(Looper.getMainLooper())
    private var link: InputConnection? = null
    /** Reports of an older connection must not change the state of the current one. */
    private var generation = 0
    private var failure = ""
    private val latch = ModifierLatch(SystemClock::elapsedRealtime)
    private val held = HeldButtons()
    private val backlog = MotionBuffer()
    private var pumping = false
    private var hintedAt = -HINT_MS

    val linked: Boolean get() = link?.connected == true

    /** While on, nothing is sent and bindings do not run. Whatever a finger was holding is let go first. */
    var editing = false
        set(value) {
            if (value && !field) settle()
            field = value
        }

    // ------------------------------------------------------------- link

    val state: LinkState
        get() {
            val computer = Computers(prefs).current
            fun state(link: Link, text: String) = LinkState(link, computer, text)
            return when {
                linked -> state(Link.LINKED, "linked")
                !configured() -> state(Link.NOT_SET_UP, "not set up")
                pin() == null -> state(Link.NO_PIN, "identity missing · set it up again")
                link == null -> state(Link.OFF, "not connected")
                failure.isEmpty() -> state(Link.CONNECTING, "connecting…")
                else -> state(Link.FAILED, failure)
            }
        }

    /** Does nothing if it is already connecting or connected, or if no computer is set up for input. */
    fun connect() {
        val pin = pin()
        if (link == null && configured() && pin != null) {
            failure = ""
            val connection = InputConnection(pin, reporter(++generation))
            link = connection
            connection.start(host(), prefs.getInt("input_port", INPUT_PORT), prefs.getString("input_token", "").orEmpty())
        }
        hooks?.onRemoteChanged()
    }

    /** The computer lets go of everything that is still held when the connection ends. */
    fun disconnect() {
        generation++
        link?.close()
        link = null
        failure = ""
        forget()
        hooks?.onRemoteChanged()
    }

    /** After the saved computer changed. */
    fun reconnect() { disconnect(); connect() }

    private fun reporter(current: Int): (Boolean, String) -> Unit = { connected, message ->
        handler.post {
            if (current == generation) {
                failure = if (connected || message == CONNECTING) "" else words(message)
                if (!connected) forget()
                hooks?.onRemoteChanged()
            }
        }
    }

    /** Nothing from before a disconnect may reach the next connection. */
    private fun forget() {
        stopRepeat(); stopPump()
        latch.clear(); held.clear()
    }

    /**
     * Ends what the fingers were doing: held buttons come up, repeating stops and motion that was not
     * sent yet is dropped. The connection and the modifiers stay.
     */
    fun settle() {
        stopRepeat(); stopPump()
        held.buttons.forEach(::up)
    }

    /** Tells the user why a touch does nothing, at most every few seconds. */
    fun explainNotLinked() {
        val time = SystemClock.elapsedRealtime()
        if (time - hintedAt < HINT_MS) return
        hintedAt = time
        val state = state
        hooks?.onRemoteMessage(when (state.link) {
            Link.NOT_SET_UP -> "No computer is set up for the trackpad and keys. Pair one under More."
            Link.NO_PIN -> "The identity of ${state.computer} is missing. Pair it again under More."
            Link.FAILED -> "${state.computer}: ${state.text}"
            else -> "Connecting to ${state.computer}…"
        })
    }

    private fun host() = prefs.getString("input_host", prefs.getString("host", "")).orEmpty().trim()
    private fun pin() = runCatching { PinnedTls.normalizePin(prefs.getString("server_pin", "").orEmpty()) }.getOrNull()
    private fun configured() = host().isNotBlank() && prefs.getInt("input_port", INPUT_PORT) in 1..65535 &&
        prefs.getString("input_token", "").orEmpty().matches(HEX32)

    // ---------------------------------------------------------- pointer

    /** Moves the pointer. Applies the saved speed, so [dx] and [dy] carry only the acceleration. */
    fun move(dx: Float, dy: Float) {
        if (editing || !linked) return
        val speed = prefs.getFloat("sensitivity", 1f)
        backlog.move(dx * speed, dy * speed)
        pumpSoon()
    }

    /** One wheel step: 4 up, 5 down, 6 left, 7 right. The caller decides what counts as natural. */
    fun scroll(button: Int) {
        if (editing || !linked) return
        backlog.scroll(button)
        pumpSoon()
    }

    /** Buttons are 1 left, 2 middle, 3 right. Active modifiers go along, and armed ones are used up. */
    fun click(button: Int) = pointer(button, InputPlan.CLICK)
    /** For a drag. The modifiers of this moment stay pressed until [up]. */
    fun down(button: Int) = pointer(button, InputPlan.DOWN)
    fun up(button: Int) = pointer(button, InputPlan.RELEASE)

    private fun pointer(button: Int, action: Int) {
        val link = link ?: return
        if (!link.connected || (editing && action != InputPlan.RELEASE)) return
        val plan = InputPlan(latch, held).apply { pointer(button, action) }
        if (plan.commands.isEmpty()) return
        flushMotion(link)
        // One by one, a full queue ends the connection. The computer then lets go of everything, so a
        // release always arrives one way or the other.
        if (!link.sendSequence(plan.commands)) plan.commands.forEach { link.send(it.op, it.data) }
        take(plan)
    }

    /** Hands motion and wheel clicks to the connection only while it has room. The rest waits and adds up. */
    private val pump = object : Runnable {
        override fun run() {
            pumping = false
            val link = link
            if (link?.connected != true) { backlog.clear(); return }
            val waiting = backlog.drain(
                { x, y -> link.trySend(PortalProtocol.MOVE, PortalProtocol.move(x, y)) },
                { button -> link.trySend(PortalProtocol.BUTTON, byteArrayOf(button.toByte(), InputPlan.CLICK.toByte())) },
            )
            if (waiting) { pumping = true; handler.postDelayed(this, PUMP_MS) }
        }
    }

    private fun pumpSoon() {
        if (!pumping) { pumping = true; handler.post(pump) }
    }

    private fun stopPump() {
        handler.removeCallbacks(pump)
        pumping = false
        backlog.clear()
    }

    /** Clicks and keys have to land where the pointer already is on the phone. */
    private fun flushMotion(link: InputConnection) {
        backlog.takeMove()?.let { (x, y) -> link.send(PortalProtocol.MOVE, PortalProtocol.move(x, y)) }
    }

    // --------------------------------------------------- bindings, keys

    /** State of a modifier key, for drawing. [bits] is the mask of its [BindingStep.Modifier]. */
    fun modifier(bits: Int): ModifierLatch.State = latch.state(bits)

    /** All modifiers that the next key gets. */
    val modifiers: Int get() = latch.mask

    /**
     * Runs a binding once. Everything is worked out first, so it is sent completely or not at all.
     * False if nothing happened. The user has been told why.
     */
    fun fire(slot: Slot): Boolean {
        if (editing) return false
        if (slot.steps.isEmpty()) {
            hooks?.onRemoteMessage("This button has nothing to do yet. Hold it to choose something.")
            return false
        }
        return perform { addAll(library.expand(slot.steps)) }
    }

    /**
     * A finger went down on a key: runs the binding and, if [KeyRepeat] allows it, repeats it until
     * [release]. The repeats keep the modifiers that were active now.
     */
    fun press(slot: Slot): Boolean {
        stopRepeat()
        val latched = latch.mask
        if (!fire(slot)) return false
        if (KeyRepeat.repeats(slot, latched)) {
            val key = slot.steps.single() as BindingStep.Key
            pressed = slot
            repeating = PortalProtocol.chord(key.key, key.mods or latched)
            handler.postDelayed(repeat, KeyRepeat.DELAY_MS)
        }
        return true
    }

    /** The finger left [slot] or the touch was taken away. Another key that is held goes on repeating. */
    fun release(slot: Slot) { if (pressed == slot) stopRepeat() }

    private var pressed: Slot? = null
    private var repeating: ByteArray? = null
    private val repeat = object : Runnable {
        override fun run() {
            val chord = repeating ?: return
            val link = link
            if (link?.connected != true) return stopRepeat()
            // On a slow connection repeats are skipped. Queued ones would go on after the finger left.
            if (link.pendingCount <= 1) { flushMotion(link); link.sendBatch(listOf(chord)) }
            handler.postDelayed(this, KeyRepeat.PERIOD_MS)
        }
    }

    private fun stopRepeat() {
        handler.removeCallbacks(repeat)
        repeating = null; pressed = null
    }

    /** Committed text from the phone's keyboard. One character with a modifier on becomes a chord. */
    fun type(text: String): Boolean = !editing && (text.isEmpty() || perform { typed(text) })

    /** A key from the phone's keyboard, by its number in [KeyCatalog]. [mods] are the ones held there. */
    fun typeKey(key: Int, mods: Int): Boolean = !editing && perform { key(key, mods) }

    private fun perform(work: InputPlan.() -> Unit): Boolean {
        val plan = InputPlan(latch, held)
        try { plan.work() } catch (e: Exception) {
            hooks?.onRemoteMessage(e.message ?: "This binding does not work. Bind it again.")
            return false
        }
        val link = link
        if (plan.commands.isNotEmpty() || plan.latch.mask != latch.mask) {
            // A modifier would be forgotten at the next attempt to connect, so it is not armed either.
            if (link?.connected != true) { explainNotLinked(); return false }
        }
        if (plan.commands.isNotEmpty() && link != null) {
            flushMotion(link)
            if (!link.sendSequence(plan.commands)) {
                hooks?.onRemoteMessage("The connection is busy. Try again.")
                return false
            }
        }
        take(plan)
        plan.actions.forEach { hooks?.onPhoneAction(it) }
        return true
    }

    private fun take(plan: InputPlan) {
        val changed = latch.armed != plan.latch.armed || latch.locked != plan.latch.locked
        latch.take(plan.latch); held.take(plan.held)
        if (changed) hooks?.onRemoteChanged()
    }

    internal companion object {
        const val INPUT_PORT = 47230
        private const val PUMP_MS = 8L
        private const val HINT_MS = 4_000L
        /** The first report of [InputConnection]. */
        private const val CONNECTING = "Connecting…"
        private val HEX32 = Regex("[0-9a-fA-F]{32}")

        /** [inputFailure] writes two lines and names the menu of version 14. */
        fun words(message: String) = message.replace("\n≡ › Setup", " · see More").replace("\n", " · ")
    }
}
