package dev.shayna.voiceportal.ui

import android.widget.LinearLayout
import dev.shayna.voiceportal.ComputerProfile
import dev.shayna.voiceportal.pairedPhoneId
import dev.shayna.voiceportal.selectedSources

/** After another computer was chosen. Its microphone never starts by itself. */
internal fun nowUsing(name: String) = "Now using $name. The microphone is off until you start it."

/**
 * The form with the details of one computer. [saved] is the name of the one to change, or null for a
 * new one, which is chosen once it is saved.
 *
 * Every address has its port beside it. The tokens are shown as dots and never leave this form except
 * into the saved profile.
 */
internal class ComputerSheet(private val host: Host, private val saved: String?) {
    private val context = host.context
    private val profile: ComputerProfile? = saved?.let(host.computers::profile)
    private val before = profile?.let { ComputerDraft.of(saved.orEmpty(), it) } ?: ComputerDraft()
    private val active get() = saved != null && saved == host.computers.current

    private val name = Field(context, "Name", "What you call it, such as desk")
    private val address = Field(context, "Address", "desk.example or 192.0.2.10", Field.Kind.ADDRESS)
    private val port = Field(context, "Port", kind = Field.Kind.NUMBER)
    private val token = Field(context, "Token", kind = Field.Kind.SECRET)
    private val pin = Field(context, "Identity of the PC", "64 characters", Field.Kind.CODE)
    private val inputAddress = Field(context, "Address", kind = Field.Kind.ADDRESS)
    private val inputPort = Field(context, "Port", kind = Field.Kind.NUMBER)
    private val inputToken = Field(context, "Token", kind = Field.Kind.SECRET)
    private val fields = mapOf(
        ComputerDraft.Place.NAME to name, ComputerDraft.Place.HOST to address, ComputerDraft.Place.PORT to port,
        ComputerDraft.Place.TOKEN to token, ComputerDraft.Place.PIN to pin, ComputerDraft.Place.INPUT_HOST to inputAddress,
        ComputerDraft.Place.INPUT_PORT to inputPort, ComputerDraft.Place.INPUT_TOKEN to inputToken,
    )

    private val sheet = Sheet(
        title = saved ?: "New computer",
        body = LinearLayout(context).apply { orientation = LinearLayout.VERTICAL; build() },
        footer = KeyButton(context).apply {
            label = if (saved == null) "Save and use it" else "Save"
            look = Look.PRIMARY; fireOnLift = true
            onPress = { save() }
        },
        mayLeave = { mayLeave() },
    )

    fun open() = host.openSheet(sheet)

    private fun LinearLayout.build() {
        name.text = before.name; address.text = before.host; port.text = before.port; token.text = before.token; pin.text = before.pin
        inputAddress.text = before.inputHost; inputPort.text = before.inputPort; inputToken.text = before.inputToken
        followAddress()

        addView(name)
        addView(SectionLabel(context, "Microphone and clipboard"))
        if (active && host.mic.snapshot.streaming)
            addView(note("The microphone is running. It stops if you change something in this part.").apply { setTextColor(Theme.GOLD) })
        addView(beside(address, port))
        addView(token)
        addView(pin)
        addView(note("Run “gruve link -check-config” on the PC and compare what it prints as pin."))

        addView(SectionLabel(context, "Trackpad and keys"))
        addView(note("They have a port and a token of their own, because the PC allows them separately. Leave the token empty if you do not use them."))
        addView(beside(inputAddress, inputPort))
        addView(inputToken)

        if (profile == null) return
        pairedPhoneId(profile.token)?.let { addView(note("In the phone list of this PC, this phone is $it.").apply { setPadding(px(2f), px(14f), px(2f), 0) }) }
        addView(KeyButton(context).apply { label = "Delete this computer"; look = Look.DANGER; fireOnLift = true; onPress = { askToDelete() } },
            LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, px(Theme.KEY_HEIGHT)).apply { topMargin = px(18f); bottomMargin = px(8f) })
    }

    private fun note(text: String) = words(context, text, Theme.TEXT_SMALL).apply { setPadding(px(2f), px(4f), px(2f), 0) }

    private fun beside(address: Field, port: Field) = LinearLayout(context).apply {
        isBaselineAligned = false
        addView(address, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        addView(port, LinearLayout.LayoutParams(px(PORT_WIDTH), LinearLayout.LayoutParams.WRAP_CONTENT).apply { marginStart = px(8f) })
    }

    /** One address for both is the rule, so nobody should have to type it twice. It follows until it is another one. */
    private fun followAddress() {
        var last = address.text
        address.onChange = { typed ->
            if (inputAddress.text == last) inputAddress.text = typed
            last = typed
        }
    }

    private fun draft() = ComputerDraft(name.text, address.text, port.text, token.text, pin.text, inputAddress.text, inputPort.text, inputToken.text)

    private fun mayLeave(): Boolean {
        if (draft() == before) return true
        host.ask("Leave without saving?", "What you changed here will be lost.", "Leave", Look.DANGER) { sheet.close() }
        return false
    }

    // ------------------------------------------------------------------ save

    private fun save() {
        fields.values.forEach { it.error = null }
        val draft = draft()
        when (val checked = draft.check(selectedSources(host.prefs).size, emptying = profile != null && (profile.token.isNotEmpty() || profile.inputToken.isNotEmpty()))) {
            is ComputerDraft.Checked.Bad -> fields.getValue(checked.place).complain(checked.text)
            is ComputerDraft.Checked.Good -> {
                val wanted = nameFor(draft, checked.profile)
                if (wanted == null) name.complain("Another computer has this name.")
                else confirmToken(checked.profile) { store(wanted, checked.profile) }
            }
        }
    }

    /** Null if the name belongs to another computer. Without a name it is the one it is saved under already, or the address. */
    private fun nameFor(draft: ComputerDraft, profile: ComputerProfile): String? {
        val computers = host.computers
        val own = saved ?: computers.names.firstOrNull { computers.profile(it)?.sameComputer(profile) == true }
        val wanted = draft.name.trim().ifEmpty { own ?: profile.host }
        return wanted.takeIf { it == own || it !in computers.names }
    }

    /** A new token on the phone is easily taken for a revoked pairing. It is none. */
    private fun confirmToken(next: ComputerProfile, go: () -> Unit) {
        val old = profile?.takeIf { it.token != next.token }?.let { pairedPhoneId(it.token) } ?: return go()
        host.ask("The old pairing stays valid", "You change the token on the phone only. The PC still accepts the old one. " +
            "To end that, remove the phone $old from the phone list on the PC.", "Save", onYes = go)
    }

    private fun store(name: String, next: ComputerProfile) {
        val computers = host.computers
        when {
            saved == null -> {
                // Entering the active computer once more only updates it, and must not switch its microphone off.
                var chosen = false
                host.changeComputer { if (save(name, next) && current != name) { select(name); chosen = true } }
                if (chosen) host.toast(nowUsing(name))
                host.resumeMic()
            }
            next == profile -> { if (name != saved) computers.rename(saved, name); host.refresh() }
            active -> {
                host.changeComputer { save(name, next, replacing = saved) }
                host.resumeMic()
            }
            else -> { computers.save(name, next, replacing = saved); host.refresh() }
        }
        sheet.close()
        host.hint("Saved")
    }

    // ---------------------------------------------------------------- delete

    private fun askToDelete() {
        val name = saved ?: return
        val id = profile?.let { pairedPhoneId(it.token) }
        host.ask("Delete $name?", "The phone forgets its addresses and tokens." + if (id == null) "" else
            " The PC still accepts this phone until you remove $id from the phone list there.", "Delete", Look.DANGER) {
            if (active) host.changeComputer { delete(name) } else { host.computers.delete(name); host.refresh() }
            sheet.close()
        }
    }

    private companion object { const val PORT_WIDTH = 92f }
}
