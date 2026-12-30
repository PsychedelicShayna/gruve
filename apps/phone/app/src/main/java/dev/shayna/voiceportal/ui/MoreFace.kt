package dev.shayna.voiceportal.ui

import android.annotation.SuppressLint
import android.content.Intent
import android.net.Uri
import android.provider.Settings
import android.view.Gravity
import android.view.View
import android.widget.LinearLayout
import dev.shayna.voiceportal.ClipboardFrame
import dev.shayna.voiceportal.FaceId
import dev.shayna.voiceportal.Link
import dev.shayna.voiceportal.MicSnapshot
import dev.shayna.voiceportal.StripSide
import dev.shayna.voiceportal.TapMode
import java.util.Locale

/**
 * What is needed now and then: the clipboard and the layout in the bottom row, and above it the
 * computers, the pointer, how the PC pastes, and what this app is. Everything takes effect at once.
 */
class MoreFace(private val host: Host) : Face {
    override val id = FaceId.MORE
    override val title = "More"
    private val context = host.context

    private val clipboard = tile("Send clipboard") { host.sendClipboard() }
    private val layout = tile("Edit layout") { host.startEditing() }.apply { sub = "move, add, rebind" }
    override val primary: View = KeyGrid(context, 2, Theme.TILE_HEIGHT).apply { addView(clipboard); addView(layout) }

    private val computers = LinearLayout(context).apply { orientation = LinearLayout.VERTICAL; clipChildren = false }
    private val noComputer = words(context, "None is saved yet. Run “gruve pair” on your PC and scan the code it shows.", Theme.TEXT_CHIP)
        .apply { setPadding(px(2f), 0, px(2f), px(8f)) }

    private val speedText = words(context, color = Theme.INK).apply { gravity = Gravity.END }
    private val speed = Slider(context, .25f, 4f, .25f).apply {
        spoken = ::times
        contentDescription = "Pointer speed"
        // The next movement of the pointer already has it, so there is nothing to refresh.
        onChange = { host.ui.speed = it; speedText.text = times(it) }
    }
    private val tapMode = MoreChoice(context, listOf(TapMode.HOLD to "Tap clicks at once", TapMode.TAPDRAG to "Tap, then drag"),
        { host.ui.tapMode }) { host.ui.tapMode = it; host.refresh() }
    private val tapText = words(context, size = Theme.TEXT_SMALL).apply { setPadding(px(2f), 0, px(2f), px(4f)) }
    private val scroll = MoreChoice(context, listOf(true to "Page follows the fingers", false to "Like a wheel"),
        { host.ui.naturalScroll }) { host.ui.naturalScroll = it; host.refresh() }
    private val strip = MoreChoice(context, listOf(StripSide.LEFT to "Left", StripSide.RIGHT to "Right", StripSide.OFF to "None"),
        { host.ui.stripSide }) { host.ui.stripSide = it; host.refresh() }
    private val swipeRight = tile("Swipe right") { host.editBinding(Selection.Setting.PREVIOUS_PANE) }
    private val swipeLeft = tile("Swipe left") { host.editBinding(Selection.Setting.NEXT_PANE) }

    private val pasteTitle = SectionLabel(context, "")
    private val paste = MoreChoice(context, ClipboardFrame.METHODS.mapIndexed { i, name -> i to name },
        { host.prefs.getInt(PASTE_METHOD, 0).coerceIn(ClipboardFrame.METHODS.indices) }) { host.prefs.edit().putInt(PASTE_METHOD, it).apply() }

    private val about = words(context, color = Theme.INK).apply { setPadding(px(2f), 0, px(2f), 0) }
    private val legacy = MoreLegacyWarning(host)

    override val more: View = LinearLayout(context).apply {
        orientation = LinearLayout.VERTICAL
        clipChildren = false; clipToPadding = false
        fun part(view: View, below: Float = 0f) = addView(view,
            LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT).apply { bottomMargin = px(below) })
        fun section(name: String) = part(SectionLabel(context, name))
        fun label(name: String) = part(words(context, name, Theme.TEXT_CHIP).apply { setPadding(px(2f), px(6f), px(2f), 0) })
        section("Computers")
        part(noComputer)
        part(computers)
        part(KeyGrid(context, 2, Theme.TILE_HEIGHT).apply {
            addView(tile("Pair a computer") { host.startPairing() }.apply { sub = "scan its QR code" })
            addView(tile("Enter details") { editComputer(host, null) }.apply { sub = "by hand" })
        }, below = 4f)

        section("Pointer")
        part(LinearLayout(context).apply {
            gravity = Gravity.CENTER_VERTICAL
            addView(words(context, "Speed", Theme.TEXT_CHIP).apply { setPadding(px(2f), 0, px(6f), 0) })
            addView(speed, LinearLayout.LayoutParams(0, px(Theme.TOUCH), 1f))
            addView(speedText, LinearLayout.LayoutParams(px(48f), LinearLayout.LayoutParams.WRAP_CONTENT))
        })
        label("Tapping and dragging"); part(tapMode.view); part(tapText)
        label("Scrolling with two fingers or the strip"); part(scroll.view)
        label("Scroll strip at the edge"); part(strip.view)
        label("Four fingers on the trackpad")
        part(KeyGrid(context, 2, Theme.TILE_HEIGHT).apply { addView(swipeRight); addView(swipeLeft) }, below = 4f)

        part(pasteTitle); part(paste.view)

        section("About"); part(about, below = 8f); part(legacy, below = 8f)
    }

    private fun tile(name: String, act: () -> Unit) =
        // The bottom row pastes on the PC or leaves this face, and the rest scrolls. None of it may happen by brushing it.
        KeyButton(host.context, Shape.TILE).apply { label = name; fireOnLift = true; onPress = act }

    override fun refresh() {
        showComputers()
        onRemoteChanged()
        onMicChanged(host.mic.snapshot)

        speed.value = host.ui.speed
        speedText.text = times(host.ui.speed)
        tapMode.refresh(); scroll.refresh(); strip.refresh(); paste.refresh()
        tapText.text = when (host.ui.tapMode) {
            TapMode.HOLD -> "Rest a finger on the pad until it ticks, then drag."
            TapMode.TAPDRAG -> "Tap, touch again and drag. Every click waits a moment, to see whether a drag follows."
        }
        swipeRight.sub = swipeNote(Selection.Setting.PREVIOUS_PANE)
        swipeLeft.sub = swipeNote(Selection.Setting.NEXT_PANE)
        pasteTitle.text = "How ${host.computers.current.ifEmpty { "the PC" }} pastes"
        about.text = "GRUVE ${host.version}"
        legacy.visibility = if (host.legacyApp) View.VISIBLE else View.GONE
    }

    private fun swipeNote(place: Selection): String {
        val slot = host.edit.slot(place) ?: return ""
        return slot.label.ifBlank { voiceTileNote(slot) }
    }

    override fun onMicChanged(mic: MicSnapshot) {
        val pc = mic.computer.ifEmpty { "PC" }
        clipboard.sub = if (mic.clipboardEnabled == false) "switched off on $pc" else "phone → $pc"
        clipboard.look = if (mic.clipboardEnabled == false) Look.WARNING else Look.NORMAL
    }

    // -------------------------------------------------------------- computers

    private fun showComputers() {
        val names = host.computers.names
        noComputer.visibility = if (names.isEmpty()) View.VISIBLE else View.GONE
        while (computers.childCount > names.size) computers.removeViewAt(computers.childCount - 1)
        while (computers.childCount < names.size) computers.addView(MoreComputerCard(host))
        names.forEachIndexed { i, name -> (computers.getChildAt(i) as MoreComputerCard).show(name) }
    }

    /** The state of the link stands on the card of the active computer. */
    override fun onRemoteChanged() {
        for (i in 0 until computers.childCount) (computers.getChildAt(i) as MoreComputerCard).showState()
    }

    companion object {
        private const val PASTE_METHOD = "paste_method"

        /** Opens the form with the details of a saved computer, or an empty one if [name] is null. [PairIntro] opens it too. */
        fun editComputer(host: Host, name: String?) = ComputerSheet(host, name).open()

        private fun times(speed: Float) = String.format(Locale.ROOT, "×%.2f", speed)
    }
}

/** One saved computer: a tap uses it, "Edit" opens its details. */
@SuppressLint("ViewConstructor")
private class MoreComputerCard(private val host: Host) : LinearLayout(host.context) {
    private var name = ""
    private val card = KeyButton(context, Shape.TILE).apply { fireOnLift = true; onPress = ::use; onHold = ::change }
    private val edit = KeyButton(context).apply { label = "Edit"; textSize = Theme.TEXT_BODY; fireOnLift = true; onPress = ::change }

    init {
        clipChildren = false
        setPadding(0, 0, 0, px(Theme.GAP))
        addView(card, LayoutParams(0, px(Theme.TILE_HEIGHT), 1f))
        addView(edit, LayoutParams(px(60f), px(Theme.TILE_HEIGHT)).apply { marginStart = px(Theme.GAP) })
    }

    fun show(name: String) {
        this.name = name
        card.label = name
        edit.spoken = "Edit $name"
        showState()
    }

    fun showState() {
        val profile = host.computers.profile(name) ?: return
        val active = name == host.computers.current
        val link = host.remote.state
        val broken = active && (link.link == Link.FAILED || link.link == Link.NO_PIN)
        val access = listOfNotNull("mic".takeIf { profile.token.isNotEmpty() }, "trackpad".takeIf { profile.inputToken.isNotEmpty() })
            .joinToString(" and ").ifEmpty { "no access set up" }
        card.look = if (broken) Look.WARNING else if (active) Look.ARMED else Look.NORMAL
        card.sub = when {
            broken -> link.text
            !active -> "${profile.host} · $access"
            // Without the trackpad there is no link that could be up or down.
            link.link == Link.NOT_SET_UP -> "in use · $access"
            else -> "${link.text} · $access"
        }
    }

    private fun change() = MoreFace.editComputer(host, name)

    private fun use() {
        if (name == host.computers.current) return host.toast("$name is the computer in use.")
        val chosen = name
        host.changeComputer { select(chosen) }
        // It may have stopped a running microphone. This says so too.
        host.toast(nowUsing(chosen))
    }
}

/** Two apps that record can take the microphone from each other without a word. */
@SuppressLint("ViewConstructor")
private class MoreLegacyWarning(host: Host) : LinearLayout(host.context) {
    init {
        orientation = VERTICAL
        background = Theme.surface(context, Theme.GOLD_FILL, Theme.GOLD_LINE)
        setPadding(px(12f), px(10f), px(12f), px(12f))
        addView(words(context, "The old Voice Portal app is still enabled. If both apps record, one of them gets only silence. Disable or uninstall the old one.", color = Theme.INK))
        addView(KeyButton(context).apply {
            label = "Open its settings"; fireOnLift = true
            onPress = {
                val settings = Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", LEGACY_APP, null))
                runCatching { host.context.startActivity(settings) }.onFailure { host.toast("Open Android's settings, then Apps, then Voice Portal.") }
            }
        }, LayoutParams(LayoutParams.MATCH_PARENT, px(Theme.KEY_HEIGHT)).apply { topMargin = px(8f) })
    }

    private companion object { const val LEGACY_APP = "dev.shayna.voiceportal" }
}
