package dev.shayna.voiceportal

/** Pointer buttons that are down, each with the modifiers that were pressed for it. */
internal class HeldButtons {
    private val masks = IntArray(4) { UP }

    val buttons: List<Int> get() = (1..3).filter { masks[it] != UP }
    operator fun contains(button: Int) = masks[button] != UP

    /** Returns the modifiers to press now. One that another button already holds is not pressed twice. */
    fun press(button: Int, modifiers: Int): Int {
        val fresh = modifiers and all().inv()
        masks[button] = (if (button in this) masks[button] else 0) or modifiers
        return fresh
    }

    /** Returns the modifiers to let go. One that another button still needs stays down. */
    fun release(button: Int): Int {
        if (button !in this) return 0
        val mask = masks[button]
        masks[button] = UP
        return mask and all().inv()
    }

    fun clear() = masks.fill(UP)
    fun copy() = HeldButtons().also { it.take(this) }
    fun take(other: HeldButtons) { other.masks.copyInto(masks) }
    private fun all() = masks.filter { it != UP }.fold(0, Int::or)

    private companion object { const val UP = -1 }
}

/**
 * Works out everything one press sends before any of it is sent, so that a broken binding never runs
 * halfway. It changes copies of the modifiers and held buttons. The caller takes them over after the
 * commands were accepted.
 */
internal class InputPlan(latch: ModifierLatch, held: HeldButtons) {
    val latch = latch.copy()
    val held = held.copy()
    val commands = ArrayList<InputConnection.Command>()
    /** For the phone, after the commands went out. */
    val actions = ArrayList<PhoneAction>()

    /** Presets have to be expanded already. A binding that is only a modifier is a tap on that modifier. */
    fun addAll(steps: List<BindingStep>) {
        val only = steps.singleOrNull()
        if (only is BindingStep.Modifier) latch.tap(only.mask) else steps.forEach(::add)
    }

    private fun add(step: BindingStep) {
        when (step) {
            is BindingStep.Key -> key(step.key, step.mods, step.mode)
            // Text is typed as it is written, so it uses up the modifiers without getting them.
            is BindingStep.Text -> { send(PortalProtocol.TEXT, PortalProtocol.text(step.value)); latch.consume() }
            is BindingStep.Action -> { send(PortalProtocol.ACTION, PortalProtocol.action(step.name)); latch.consume() }
            is BindingStep.Modifier -> latch.toggle(step.mask)
            is BindingStep.Pointer -> pointer(step.button, when (step.mode) {
                KeyMode.TAP -> CLICK; KeyMode.PRESS -> DOWN; KeyMode.RELEASE -> RELEASE
            })
            is BindingStep.Local, BindingStep.Keyboard -> actions += checkNotNull(PhoneAction.of(step))
            is BindingStep.Preset -> error("Missing preset: ${step.name}")
            is BindingStep.Unknown -> error("This button has an action that this version does not know. Update the app or bind it again.")
        }
    }

    fun key(key: Int, mods: Int, mode: KeyMode = KeyMode.TAP) =
        send(PortalProtocol.KEY, PortalProtocol.chord(key, mods or latch.consume(), mode.wire))

    /**
     * Text from the phone's keyboard. A single character with a modifier on is a chord. Text that the
     * key list covers goes as key taps, which every program accepts, and the rest as text.
     */
    fun typed(text: String) {
        if (text.isEmpty()) return
        if (latch.mask != 0 && text.length == 1) {
            KeyCatalog.characterKey(text[0])?.let { (key, mods) -> return key(key, mods) }
        }
        val keys = text.map(KeyCatalog::characterKey)
        if (null in keys) send(PortalProtocol.TEXT, PortalProtocol.text(text))
        else keys.filterNotNull().forEach { (key, mods) -> send(PortalProtocol.KEY, PortalProtocol.chord(key, mods)) }
        latch.consume()
    }

    /**
     * A pointer button carries no modifiers on the wire, so they are pressed as keys around it. For a
     * drag they stay down until the button comes up.
     */
    fun pointer(button: Int, action: Int) {
        require(button in 1..3 && action in RELEASE..CLICK) { "Invalid pointer button" }
        when (action) {
            CLICK -> {
                // The computer ends the session when a button that is held is clicked.
                if (button in held) return
                val fresh = held.press(button, latch.consume())
                modifiers(fresh, KeyMode.PRESS)
                button(button, CLICK)
                modifiers(held.release(button), KeyMode.RELEASE)
            }
            DOWN -> {
                modifiers(held.press(button, latch.consume()), KeyMode.PRESS)
                button(button, DOWN)
            }
            RELEASE -> {
                button(button, RELEASE)
                modifiers(held.release(button), KeyMode.RELEASE)
            }
        }
    }

    private fun modifiers(mask: Int, mode: KeyMode) {
        val keys = ModifierLatch.keys(mask)
        for (key in if (mode == KeyMode.RELEASE) keys.reversed() else keys)
            send(PortalProtocol.KEY, PortalProtocol.chord(key, 0, mode.wire))
    }

    private fun button(button: Int, action: Int) = send(PortalProtocol.BUTTON, byteArrayOf(button.toByte(), action.toByte()))
    private fun send(op: Int, data: ByteArray) { commands += InputConnection.Command(op, data) }

    companion object {
        const val RELEASE = 0
        const val DOWN = 1
        const val CLICK = 2
    }
}
