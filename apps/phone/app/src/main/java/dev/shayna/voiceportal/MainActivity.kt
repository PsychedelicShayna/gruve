package dev.shayna.voiceportal

import android.Manifest
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.SharedPreferences
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.view.Gravity
import android.view.View
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.widget.FrameLayout
import dev.shayna.voiceportal.ui.BindingRequest
import dev.shayna.voiceportal.ui.BindingSheet
import dev.shayna.voiceportal.ui.Box
import dev.shayna.voiceportal.ui.DeckView
import dev.shayna.voiceportal.ui.EditBar
import dev.shayna.voiceportal.ui.EditSession
import dev.shayna.voiceportal.ui.Engine
import dev.shayna.voiceportal.ui.Face
import dev.shayna.voiceportal.ui.Host
import dev.shayna.voiceportal.ui.KeysFace
import dev.shayna.voiceportal.ui.MicFace
import dev.shayna.voiceportal.ui.MoreFace
import dev.shayna.voiceportal.ui.Notice
import dev.shayna.voiceportal.ui.PadView
import dev.shayna.voiceportal.ui.PairIntro
import dev.shayna.voiceportal.ui.ScreenState
import dev.shayna.voiceportal.ui.Selection
import dev.shayna.voiceportal.ui.Sheet
import dev.shayna.voiceportal.ui.SheetStack
import dev.shayna.voiceportal.ui.Shell
import dev.shayna.voiceportal.ui.StatusLine
import dev.shayna.voiceportal.ui.TabRail
import dev.shayna.voiceportal.ui.Theme
import dev.shayna.voiceportal.ui.VoiceFace
import dev.shayna.voiceportal.ui.ask
import dev.shayna.voiceportal.ui.px

/**
 * The one screen of the app: the trackpad, with everything else in a drawer under it. This class puts
 * the parts together, holds the [ScreenState] and does for the views what needs an activity. What the
 * parts look like and how they react to a finger is their own business, see [Host] and [Face].
 *
 * Rotation does not create a new activity; the parts only get other places. Changes that do create
 * one, such as another font size, hand over the [Engine], so that the link and the undo steps survive.
 */
class MainActivity : Activity(), Host, RemoteHooks {
    /** What the next activity takes over. Neither part knows a view. */
    private class Kept(val engine: Engine, val state: ScreenState)

    private lateinit var engine: Engine
    private lateinit var state: ScreenState
    private var resumed = false
    /** The scanner is on its way or in front. A second tap must not open another one. */
    private var pairing = false
    private var introSkipped = false
    private var legacyTold = false
    /** The phone keyboard was seen since typing began, so its absence means that it was closed. */
    private var keyboardSeen = false
    private var insets: WindowInsets? = null

    private lateinit var root: FrameLayout
    private lateinit var shell: Shell
    private lateinit var status: StatusLine
    private lateinit var pad: PadView
    private lateinit var deck: DeckView
    private lateinit var rail: TabRail
    private lateinit var editBar: EditBar
    private lateinit var intro: PairIntro
    private lateinit var sheets: SheetStack
    private lateinit var bubble: Notice
    private lateinit var faces: Map<FaceId, Face>
    private val onEdit = ::editChanged

    override val context: Context get() = this
    override val prefs: SharedPreferences get() = engine.prefs
    override val ui: UiState get() = engine.ui
    override val remote: Remote get() = engine.remote
    override val mic: MicControl get() = engine.mic
    override val library: BindingLibrary get() = engine.library
    override val edit: EditSession get() = engine.edit
    override val computers: Computers get() = engine.computers

    override val face get() = state.face
    override val detent get() = if (landscape) Detent.OPEN else state.detent
    override val typing get() = state.typing
    override val editing get() = state.editing
    override var landscape = false
        private set
    override val hasComputer: Boolean
        get() = !prefs.getString("token", "").isNullOrEmpty() || !prefs.getString("input_token", "").isNullOrEmpty()
    override var legacyApp = false
        private set
    override val version: String by lazy { packageManager.getPackageInfo(packageName, 0).versionName.orEmpty() }

    // ------------------------------------------------------------ lifecycle

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val kept = lastNonConfigurationInstance as? Kept
        engine = kept?.engine ?: Engine(applicationContext)
        if (kept == null) {
            if (!prefs.contains(StreamService.PREF_VOICE_ENABLED)) prefs.edit().putBoolean(StreamService.PREF_VOICE_ENABLED, true).apply()
            computers.sync()
        }
        state = kept?.state ?: ScreenState(ui.face, ui.detent)
        landscape = resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE
        build()
        remote.hooks = this
        mic.onChanged = ::micChanged
        edit.addListener(onEdit)
        refresh()
        if (typing) deck.editor.showKeyboard()
    }

    private fun build() {
        faces = listOf(KeysFace(this), VoiceFace(this), MicFace(this), MoreFace(this)).associateBy { it.id }
        status = StatusLine(this)
        pad = PadView(this)
        deck = DeckView(this, faces)
        rail = TabRail(this, onTab = ::tapTab, onType = ::startTyping)
        editBar = EditBar(this)
        shell = Shell(this, status, pad, deck, rail, editBar)
        intro = PairIntro(this).apply { visibility = View.GONE }
        sheets = SheetStack(this).apply { onOpenChanged = ::sheetsChanged }
        bubble = Notice(this, Theme.TEXT_BODY, Theme.INK).apply {
            background = Theme.surface(context, Theme.SHELL, Theme.SHEET_LINE)
            setPadding(px(14f), px(9f), px(14f), px(9f))
            maxWidth = px(320f)
        }
        deck.editor.onTextCommitted = remote::type
        deck.editor.onKey = remote::typeKey
        deck.editor.sendAtOnce = { remote.modifiers != 0 }

        val fill = FrameLayout.LayoutParams.MATCH_PARENT
        val wrap = FrameLayout.LayoutParams.WRAP_CONTENT
        root = FrameLayout(this).apply {
            addView(shell, FrameLayout.LayoutParams(fill, fill))
            addView(intro, FrameLayout.LayoutParams(fill, fill))
            addView(sheets, FrameLayout.LayoutParams(fill, fill))
            addView(bubble, FrameLayout.LayoutParams(wrap, wrap, Gravity.BOTTOM or Gravity.CENTER_HORIZONTAL))
            setOnApplyWindowInsetsListener { _, new -> insets = new; keyboardMoved(); place(); new }
        }
        deck.addOnLayoutChangeListener { _, _, _, _, _, _, _, _, _ -> placeNotice() }
        // The window has no insets controller before it has content: asking for one earlier crashes on Android 11+.
        setContentView(root)
        drawBehindBars()
    }

    override fun onResume() {
        super.onResume()
        resumed = true
        pairing = false
        legacyApp = runCatching { packageManager.getApplicationInfo(LEGACY_APP, 0).enabled }.getOrDefault(false)
        remote.connect()
        mic.resume()
        mic.autoStart()
        watch()
        refresh()
        faces.getValue(face).onShown()
        applyImmersive()
        // Not over the first page: there the notice would lie on the buttons that connect a PC. The More tab keeps saying it.
        if (legacyApp && !legacyTold && intro.visibility != View.VISIBLE) {
            legacyTold = true
            toast("The old Voice Portal app is also enabled. Two recorders can silence your mic.")
        }
    }

    override fun onPause() {
        resumed = false
        pad.settle()
        faces.getValue(face).onHidden()
        // Android may end the app from here on. The undo steps stay for as long as it does not.
        edit.save()
        if (isChangingConfigurations) remote.settle() else remote.disconnect()
        mic.pause()
        watch()
        super.onPause()
    }

    override fun onRetainNonConfigurationInstance(): Any? {
        remote.hooks = null
        mic.onChanged = null
        edit.removeListener(onEdit)
        return Kept(engine, state)
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        pad.settle()
        landscape = newConfig.orientation == Configuration.ORIENTATION_LANDSCAPE
        // The phone keyboard goes away and comes back while the phone turns. That is not the user closing it.
        keyboardSeen = false
        applyImmersive()
        watch()
        refresh()
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        // Android shows its bars for a dialog or the notifications, and leaves them there.
        if (hasFocus) applyImmersive()
    }

    @Deprecated("Without the opt-in to OnBackInvokedCallback, Back still comes here")
    override fun onBackPressed() {
        if (sheets.back()) return
        val next = if (intro.visibility == View.VISIBLE) null else state.back(folds = !landscape)
        @Suppress("DEPRECATION")
        if (next == null) super.onBackPressed() else go(next)
    }

    // ----------------------------------------------------------- the window

    /** The app draws behind Android's bars and keeps clear of them by the insets. */
    private fun drawBehindBars() {
        window.statusBarColor = Theme.SHELL
        window.navigationBarColor = Theme.PANEL
        if (Build.VERSION.SDK_INT >= 29) { window.isStatusBarContrastEnforced = false; window.isNavigationBarContrastEnforced = false }
        if (Build.VERSION.SDK_INT >= 30) window.setDecorFitsSystemWindows(false)
        applyImmersive()
    }

    /** In landscape there is no height to give away, so Android's bars hide until they are pulled in. */
    private fun applyImmersive() {
        val immersive = landscape && intro.visibility != View.VISIBLE
        if (Build.VERSION.SDK_INT >= 30) {
            val bars = window.insetsController ?: return
            if (immersive) {
                bars.systemBarsBehavior = WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
                bars.hide(WindowInsets.Type.systemBars())
            } else bars.show(WindowInsets.Type.systemBars())
        } else @Suppress("DEPRECATION") {
            val behind = View.SYSTEM_UI_FLAG_LAYOUT_STABLE or View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN or View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
            window.decorView.systemUiVisibility = if (immersive)
                behind or View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY or View.SYSTEM_UI_FLAG_FULLSCREEN or View.SYSTEM_UI_FLAG_HIDE_NAVIGATION else behind
        }
    }

    /** The height of the phone keyboard with the navigation bar under it, or 0. */
    private fun keyboardHeight(insets: WindowInsets): Int = if (Build.VERSION.SDK_INT >= 30) {
        if (insets.isVisible(WindowInsets.Type.ime())) insets.getInsets(WindowInsets.Type.ime()).bottom else 0
    } else @Suppress("DEPRECATION") {
        // Before Android 11 it counts as a system window. The stable insets are those of the bars alone.
        insets.systemWindowInsetBottom.takeIf { it > insets.stableInsetBottom + px(80f) } ?: 0
    }

    private fun barEdges(insets: WindowInsets): Box = if (Build.VERSION.SDK_INT >= 30) {
        insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout()).let { Box(it.left, it.top, it.right, it.bottom) }
    } else @Suppress("DEPRECATION") {
        Box(insets.systemWindowInsetLeft, insets.systemWindowInsetTop, insets.systemWindowInsetRight,
            minOf(insets.systemWindowInsetBottom, insets.stableInsetBottom))
    }

    /** The keyboard has a key of its own that closes it. Typing ends then too. */
    private fun keyboardMoved() {
        val shown = (insets?.let(::keyboardHeight) ?: 0) > 0
        if (!typing) keyboardSeen = false
        else if (shown) keyboardSeen = true
        else if (keyboardSeen) stopTyping()
    }

    private fun place() {
        val insets = insets ?: return
        val bars = barEdges(insets)
        val above = bars.copy(bottom = maxOf(bars.bottom, keyboardHeight(insets)))
        // A keyboard that belongs to a field in a sheet covers the deck and does not push it up.
        shell.edges = if (typing) above else bars
        sheets.setEdges(above)
        intro.setPadding(bars.left, bars.top, bars.right, bars.bottom)
        val margins = bubble.layoutParams as FrameLayout.LayoutParams
        margins.setMargins(bars.left + px(16f), bars.top, bars.right + px(16f),
            above.bottom + px(18f) + if (typing) 0 else px(Theme.RAIL_HEIGHT))
        bubble.layoutParams = margins
        placeNotice()
    }

    /** Beside the deck, because a notice is often about the key there that was just touched. A sheet covers the deck anyway. */
    private fun placeNotice() {
        val bottom = root.height - (bubble.layoutParams as FrameLayout.LayoutParams).bottomMargin
        val covered = sheets.isOpen || intro.visibility == View.VISIBLE
        bubble.translationX = if (covered || !landscape) 0f else (deck.left - root.width) / 2f
        bubble.translationY = if (covered || landscape) 0f else (deck.top - px(8f) - bottom).coerceAtMost(0).toFloat()
    }

    // ------------------------------------------------- what the screen shows

    /** The only place where [state] changes. Everything that belongs to a change happens here, whoever asked for it. */
    private fun go(next: ScreenState) {
        val old = state
        if (next == old) return
        // What the keyboard is still composing was meant for the computer, and edit mode sends nothing.
        if (!next.typing) commitTyping()
        state = next
        if (next.face != old.face) ui.face = next.face
        if (next.detent != old.detent) ui.detent = next.detent

        if (next.editing != old.editing) {
            pad.settle()
            // The other order would let a drag end in the middle of edit mode.
            remote.editing = next.editing
            if (next.editing) edit.begin() else { edit.end(); hint("Saved") }
        }
        if (next.face != old.face && resumed) faces.getValue(old.face).onHidden()
        if (old.typing && !next.typing) deck.editor.hideKeyboard()
        watch()
        refresh()
        if (next.face != old.face && resumed) faces.getValue(next.face).onShown()
        if (!old.typing && next.typing) { keyboardSeen = false; deck.editor.showKeyboard() }
        if (old.typing && !next.typing) shell.requestFocus()
    }

    override fun refresh() {
        shell.landscape = landscape
        shell.bar = when { editing -> Shell.Bar.EDIT; typing -> Shell.Bar.NONE; else -> Shell.Bar.RAIL }
        showIntro(!hasComputer && computers.names.isEmpty() && !introSkipped)
        visibleFaces().forEach(Face::refresh)
        status.refresh(); pad.refresh(); deck.refresh(); rail.refresh(); editBar.refresh()
        place()
    }

    /** The bottom row of Keys is also visible while typing. */
    private fun visibleFaces() = listOf(face, if (typing) FaceId.KEYS else face).distinct().map(faces::getValue)

    private fun showIntro(show: Boolean) {
        if (show == (intro.visibility == View.VISIBLE)) return
        intro.visibility = if (show) View.VISIBLE else View.GONE
        hideFromScreenReader()
        applyImmersive()
    }

    private fun sheetsChanged(open: Boolean) {
        if (open) pad.settle()
        placeNotice()
        hideFromScreenReader()
    }

    private fun hideFromScreenReader() {
        fun View.behind(other: Boolean) {
            importantForAccessibility = if (other) View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS else View.IMPORTANT_FOR_ACCESSIBILITY_AUTO
        }
        shell.behind(sheets.isOpen || intro.visibility == View.VISIBLE)
        intro.behind(sheets.isOpen)
    }

    /** The PC is asked while something is on the screen that shows its answers, and once more whenever that opens. */
    private fun watch() {
        mic.watching = resumed && !typing && detent != Detent.CLOSED && (face == FaceId.MIC || face == FaceId.VOICE)
    }

    /** In landscape there is nothing to fold, and folding it unseen would be a surprise after turning back. */
    private fun tapTab(tab: FaceId) { if (!landscape || tab != face) go(state.tapTab(tab)) }

    override fun showFace(face: FaceId, detent: Detent?) { if (!editing) go(state.show(face, detent)) }
    override fun setDetent(detent: Detent) {
        // The same height again: the deck was dragged and let go, and has to be told to move back.
        if (detent == state.detent || landscape) deck.refresh() else go(state.settle(detent))
    }

    override fun startTyping() { if (!editing) go(state.type(true)) }
    override fun stopTyping() = go(state.type(false))

    override fun startEditing(selection: Selection?) {
        val entering = !editing
        go(state.edit(true))
        edit.selection = selection
        if (entering) hint(when (edit.selection) {
            null -> "Hold empty space to add a button. Tap empty space to leave."
            is Selection.Voice -> "Selected. Hold it to rebind."
            else -> "Selected. Drag to move, hold to rebind."
        }, keep = true)
    }

    override fun stopEditing() = go(state.edit(false))

    // ------------------------------------------------------- what changed

    override fun onRemoteChanged() {
        status.refresh()
        pad.onRemoteChanged()
        visibleFaces().forEach(Face::onRemoteChanged)
    }

    override fun onRemoteMessage(text: String) = toast(text)

    override fun onPhoneAction(action: PhoneAction) {
        when (action) {
            PhoneAction.OPEN_KEYS -> showFace(FaceId.KEYS, Detent.OPEN)
            PhoneAction.OPEN_VOICE -> showFace(FaceId.VOICE, Detent.OPEN)
            PhoneAction.OPEN_MIC -> showFace(FaceId.MIC, Detent.OPEN)
            PhoneAction.OPEN_MORE -> showFace(FaceId.MORE, Detent.OPEN)
            PhoneAction.OPEN_AUX -> {
                edit.deck.auxPage.let { if (it >= 0) ui.page = it }
                showFace(FaceId.KEYS, Detent.OPEN)
                refresh()
            }
            PhoneAction.TOGGLE_KEYBOARD -> if (typing) stopTyping() else startTyping()
            PhoneAction.SHOW_KEYBOARD -> startTyping()
            PhoneAction.TOGGLE_MUTE -> {
                mic.toggleMute()
                hint(if (mic.muted) "Muted. The mic sends silence." else "Unmuted")
            }
            PhoneAction.TOGGLE_DECK -> if (!editing) { stopTyping(); tapTab(face) }
        }
    }

    private fun micChanged(snapshot: MicSnapshot) {
        status.refresh()
        rail.refresh()
        visibleFaces().forEach { it.onMicChanged(snapshot) }
    }

    private fun editChanged() {
        visibleFaces().forEach(Face::refresh)
        pad.refresh(); deck.refresh(); editBar.refresh()
    }

    // --------------------------------------------------- bindings and sheets

    override fun press(slot: Slot): Boolean { commitTyping(); return remote.press(slot) }
    override fun release(slot: Slot) = remote.release(slot)
    override fun fire(slot: Slot): Boolean { commitTyping(); return remote.fire(slot) }
    override fun commitTyping() { if (typing) deck.editor.finishComposition() }

    override fun openSheet(sheet: Sheet) {
        stopTyping()
        sheets.open(sheet)
    }

    override fun closeSheets() = sheets.closeAll()
    override fun openBinding(request: BindingRequest) = BindingSheet.open(this, request)

    override fun editBinding(selection: Selection) {
        val before = edit.slot(selection)
        // The sheet stays open for a while. It must not change something that is no longer what it showed.
        fun apply(slot: Slot?) {
            if (edit.slot(selection) != before) return toast("This button changed in the meantime. Nothing was saved.")
            if (slot == null && selection is Selection.Pad) edit.changePad(edit.pad.filter { it.id != selection.id })
            else edit.rebind(selection, if (slot != null && selection == Selection.Setting.TMUX_PREFIX) prefix(slot) else slot)
        }
        openBinding(BindingRequest(
            title = when (selection) {
                Selection.Setting.TMUX_PREFIX -> "tmux prefix"
                Selection.Setting.PREVIOUS_PANE -> "Four-finger swipe to the right"
                Selection.Setting.NEXT_PANE -> "Four-finger swipe to the left"
                else -> before?.label?.takeIf { it.isNotBlank() }?.let { "Bind “$it”" } ?: "New button"
            },
            slot = before ?: Slot(""),
            reset = edit.default(selection),
            keyOnly = selection == Selection.Setting.TMUX_PREFIX,
            onRemove = if (selection is Selection.Setting || before == null) null else ({ apply(null) }),
            onResult = ::apply,
        ))
    }

    /** The prefix is named after its key, because the keys that send it are labelled with that name. */
    private fun prefix(slot: Slot): Slot {
        val key = slot.steps.singleOrNull() as? BindingStep.Key ?: return slot
        return slot.copy(label = KeyCatalog.chordLabel(key.key, key.mods))
    }

    override fun toast(text: String) { placeNotice(); bubble.show(text, (2_000L + text.length * 35L).coerceAtMost(7_000L)) }
    override fun hint(text: String, keep: Boolean) = shell.hint.show(text, if (keep) null else 1_800L)

    // ------------------------------------------------- computer and microphone

    override fun changeComputer(change: Computers.() -> Unit) {
        fun audio() = computers.active.run { listOf(host, port, token, serverPin) }
        val before = audio()
        val streaming = mic.snapshot.streaming
        remote.disconnect()
        computers.change()
        if (resumed) remote.connect()
        // The microphone keeps to the address it was started with, so it can only go on if that is still right.
        if (streaming && audio() != before) { mic.stop(); toast("The microphone was stopped. It belonged to the old connection.") }
        if (!mic.snapshot.streaming) mic.computerChanged()
        introSkipped = false
        refresh()
    }

    override fun startPairing() {
        if (pairing) return
        // A microphone that has failed sends nothing, and pairing again may be what repairs it.
        if (mic.snapshot.state == MicState.FAILED) mic.stop()
        if (mic.snapshot.streaming) return toast("Stop the microphone before you pair a computer.")
        // Pairing overwrites the plain fields. The computer that is in them now has to be saved before.
        computers.sync()
        pairing = true
        @Suppress("DEPRECATION")
        startActivityForResult(Intent(this, PairActivity::class.java), REQUEST_PAIR)
    }

    override fun skipPairing() { introSkipped = true; refresh() }

    @Deprecated("The framework has no other way without AndroidX")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        @Suppress("DEPRECATION")
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode != REQUEST_PAIR) return
        if (resultCode != RESULT_OK) return computers.sync()
        sheets.closeAll()
        lateinit var name: String
        // Android calls this before onResume, which connects.
        changeComputer { name = adopt() }
        toast("Paired with $name. The microphone is off until you start it.")
    }

    override fun startMic() = micAnswered(mic.start())
    override fun resumeMic() { if (mic.autoStart() == MicStart.NEEDS_PERMISSION) askForMic() }

    private fun askForMic() {
        val missing = mic.missingPermissions()
        if (missing.isNotEmpty()) requestPermissions(missing.toTypedArray(), REQUEST_MIC)
    }

    private fun micAnswered(result: MicStart) {
        when (result) {
            MicStart.STARTED, MicStart.RUNNING, MicStart.DISABLED -> Unit
            MicStart.NEEDS_PERMISSION -> askForMic()
            MicStart.NOT_SET_UP -> {
                toast("Set up a computer first.")
                showFace(FaceId.MORE, Detent.OPEN)
            }
            MicStart.REFUSED ->
                if (shouldShowRequestPermissionRationale(Manifest.permission.RECORD_AUDIO)) toast("Without the permission the microphone stays off.")
                else ask("Microphone permission", "Android does not ask for it any more. Open the settings of GRUVE, then Permissions, and allow the microphone.",
                    "Open settings") {
                    startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", packageName, null)))
                }
        }
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode != REQUEST_MIC) return
        val result = mic.permissionsAnswered()
        // No results at all: the question was interrupted, and nobody said no.
        if (grantResults.isNotEmpty() || checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) micAnswered(result)
    }

    override fun fixMic(fix: MicFix) = when (fix) {
        MicFix.PAIR -> startPairing()
        MicFix.ALLOW_MIC, MicFix.RESTART -> startMic()
        MicFix.CHECK -> mic.check()
        MicFix.SOURCES -> showFace(FaceId.MIC, Detent.OPEN)
    }

    override fun sendClipboard() {
        if (prefs.getString("host", "").isNullOrBlank() || prefs.getString("token", "").isNullOrEmpty()) return toast("Set up a computer first.")
        // The answer of the PC comes later; by then this screen may be gone.
        ClipboardActions.sendWithSavedSettings(this) { if (!isDestroyed) toast(it) }
    }

    private companion object {
        const val REQUEST_MIC = 1
        const val REQUEST_PAIR = 101
        const val LEGACY_APP = "dev.shayna.voiceportal"
    }
}
