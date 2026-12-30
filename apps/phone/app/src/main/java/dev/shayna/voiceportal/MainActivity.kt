package dev.shayna.voiceportal

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.app.AlertDialog
import android.content.ClipboardManager
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.graphics.Color
import android.graphics.Rect
import android.graphics.RectF
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.text.SpannableString
import android.text.Spanned
import android.text.style.ForegroundColorSpan
import android.util.TypedValue
import android.view.MotionEvent
import android.view.View
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.widget.AdapterView
import android.widget.ArrayAdapter
import android.widget.Button
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.PopupMenu
import android.widget.ScrollView
import android.widget.SeekBar
import android.widget.Spinner
import android.widget.TextView
import android.widget.Toast
import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.Executors

/**
 * Home is the INPUT screen: a deck (arrows in the top row, tmux row, menu +
 * speed, sticky modifiers) and a pad that never scrolls. Portrait stacks the
 * deck over the pad; landscape puts it in a left-hand column beside a
 * four-finger pad. AUDIO, CLIPBOARD and SETUP are full screens behind the
 * menu; the PC connection is edited only in SETUP and routed from prefs.
 */
class MainActivity : Activity() {
    private enum class Screen { INPUT, AUDIO, CLIPBOARD, SETUP, PAIR }

    // SETUP
    private lateinit var host: EditText
    private lateinit var port: EditText
    private lateinit var token: EditText
    private lateinit var serverPin: EditText
    private lateinit var inputHost: EditText
    private lateinit var inputPort: EditText
    private lateinit var inputToken: EditText
    private lateinit var setupNote: TextView
    // AUDIO
    private lateinit var micAction: Button
    private lateinit var micTitle: TextView
    private lateinit var micDetail: TextView
    private lateinit var micDetails: View
    private var micDetailsScreen = Screen.AUDIO
    private lateinit var micIcon: android.widget.ImageView
    private lateinit var toggle: Button
    private lateinit var status: TextView
    private lateinit var sourceTable: LinearLayout
    private lateinit var spectrogram: SpectrogramView
    private lateinit var vizToggle: Button
    private lateinit var vizSource: Button
    private lateinit var vizScale: Button
    // CLIPBOARD
    private lateinit var clipState: TextView
    private lateinit var pasteMethod: Spinner
    // INPUT
    private lateinit var inputState: TextView
    private lateinit var trackpad: ThumbPad
    private lateinit var padFrame: FrameLayout
    private lateinit var padButtons: PadButtonLayer
    private lateinit var keyboardPanel: KeyboardPanel
    private lateinit var scrollStrip: TextView
    private lateinit var auxGrid: LinearLayout
    private lateinit var auxToggle: Button
    private lateinit var menuButton: Button
    private lateinit var prefixButton: Button
    private lateinit var panePrevious: Button
    private lateinit var paneNext: Button
    private lateinit var speedLabel: TextView
    private lateinit var sensitivity: SeekBar
    private lateinit var screens: Map<Screen, View>
    private val auxButtons = mutableListOf<Button>()
    private val modifierButtons = mutableListOf<Pair<Button, Int>>()

    private val prefs by lazy { getSharedPreferences("settings", MODE_PRIVATE) }
    private val bindingLibrary by lazy { BindingLibrary(prefs, ::prefixSlot) }
    private val handler = Handler(Looper.getMainLooper())
    private var landscape = false
    private var screen = Screen.INPUT
    private var pairingOpen = false
    private var editing = false
    private var auxOpen = false
    private var visible = false
    private var visual = true
    private var input: InputConnection? = null
    private var inputGeneration = 0
    private var connecting = false
    private var lastInputFailure = ""
    private var modifiers = 0
    private var healthBusy = false
    private var healthGeneration = 0L
    private var checkedAt = 0L
    private var nextHealth = 0L
    private var results = emptyList<Doctor.Result>()
    private var dx = 0f
    private var dy = 0f
    private var motionPosted = false
    /** Scroll clicks per X11 button (4-7) waiting for transport room; opposite directions cancel. */
    private val wheel = IntArray(8)
    private var lastHintAt = 0L
    private var clipText: String? = null
    private var visualizedPort = 0

    private val clipboardListener = ClipboardManager.OnPrimaryClipChangedListener { if (hasWindowFocus()) refreshClipboardState() }
    private val tick = object : Runnable {
        override fun run() {
            if (!visible) return
            render()
            // A receipt probe needs a reference packet from each working stream.
            val streams = StreamService.streamers
            val due = if (streams.isEmpty()) checkedAt == 0L
                else streams.all { it.error != null || it.lastSequence != null }
            if (due && !healthBusy && SystemClock.elapsedRealtime() >= nextHealth) doctor(false)
            handler.postDelayed(this, 500)
        }
    }
    /** Hands accumulated motion and scroll to the transport only while it has room; the rest waits here. */
    private val motion = object : Runnable {
        override fun run() {
            motionPosted = false
            if (pump()) { motionPosted = true; handler.postDelayed(this, 8) }
        }
    }
    private var repeating: (() -> Unit)? = null
    private val repeat = object : Runnable {
        override fun run() {
            val again = repeating ?: return
            if ((input?.pendingCount ?: 0) <= 1) again()
            handler.postDelayed(this, REPEAT_MS)
        }
    }


    private fun keySlot(label: String, key: Int, mods: Int = 0) =
        Slot(label, listOf(BindingStep.Key(key, mods)))

    /** The 16 Aux keys; core operations never come from here. */
    private val auxDefaults = listOf(
        keySlot("S-Tab", 61, 4),
        Slot("Win‹", listOf(BindingStep.Preset("tmux.prefix"), BindingStep.Key(16))),
        Slot("Win›", listOf(BindingStep.Preset("tmux.prefix"), BindingStep.Key(14))),
        keySlot("Bksp", 59),
        keySlot("C+C", 3, 1), keySlot("C+V", 22, 1), keySlot("C+L", 12, 1), keySlot("C+A", 1, 1),
        keySlot("Delete", 58), keySlot("Space", 60), keySlot("Home", 49), keySlot("End", 50),
        keySlot("PgUp", 55), keySlot("PgDn", 56), keySlot("C+R", 18, 1), keySlot("C+D", 4, 1),
    )
    /** Pad zones in ThumbPad order: Esc, Tab, STT, Enter, then the corner. */
    private val zoneDefaults = listOf(
        keySlot("Esc", 63), keySlot("Tab", 61), keySlot("STT", 60, 1), keySlot("Enter", 62),
        Slot("R-click", listOf(BindingStep.Pointer(3))),
    )
    private val paneDefaults = listOf(
        Slot("‹Pane", listOf(BindingStep.Preset("tmux.previousPane"))),
        Slot("Pane›", listOf(BindingStep.Preset("tmux.nextPane"))),
    )
    private val prefixDefault = listOf(keySlot("C-b", 2, 1))
    /** Pre-redesign defaults identify untouched slots without replacing custom bindings. */
    private val oldGridDefaults = listOf(
        keySlot("Esc", 63), keySlot("Tab", 61), keySlot("Enter", 62), keySlot("Bksp", 59),
        keySlot("C+C", 3, 1), keySlot("C+V", 22, 1), keySlot("C+L", 12, 1), keySlot("C+A", 1, 1),
        keySlot("Delete", 58), keySlot("Space", 60), keySlot("Home", 49), keySlot("End", 50),
        keySlot("Left", 51), keySlot("Up", 53), keySlot("Down", 54), keySlot("Right", 52),
    )
    private val oldZoneDefaults = listOf(
        keySlot("Esc", 63), Slot("Pane→", listOf(BindingStep.Key(2, 1), BindingStep.Key(15))),
        keySlot("Enter", 62), keySlot("STT", 60, 1), Slot("R-click", listOf(BindingStep.Pointer(3))),
    )

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (!prefs.contains(StreamService.PREF_VOICE_ENABLED)) {
            prefs.edit().putBoolean(StreamService.PREF_VOICE_ENABLED, true).apply()
        }
        window.statusBarColor = Color.BLACK; window.navigationBarColor = Color.BLACK
        if (Build.VERSION.SDK_INT >= 29) { window.isStatusBarContrastEnforced = false; window.isNavigationBarContrastEnforced = false }
        setContentView(R.layout.activity_main)
        landscape = resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE

        host = findViewById(R.id.host)
        port = findViewById(R.id.port)
        token = findViewById(R.id.token)
        serverPin = findViewById(R.id.server_pin)
        inputHost = findViewById(R.id.input_host)
        inputPort = findViewById(R.id.input_port)
        inputToken = findViewById(R.id.input_token)
        setupNote = findViewById(R.id.setup_note)
        micAction = findViewById(R.id.mic_action)
        micTitle = findViewById(R.id.mic_title)
        micDetail = findViewById(R.id.mic_detail)
        micDetails = findViewById(R.id.mic_details)
        micIcon = findViewById(R.id.mic_icon)
        toggle = findViewById(R.id.toggle)
        status = findViewById(R.id.status)
        sourceTable = findViewById(R.id.source_table)
        spectrogram = findViewById(R.id.spectrogram)
        vizToggle = findViewById(R.id.viz_toggle)
        vizSource = findViewById(R.id.viz_source)
        vizScale = findViewById(R.id.viz_scale)
        clipState = findViewById(R.id.clip_state)
        pasteMethod = findViewById(R.id.paste_method)
        inputState = findViewById(R.id.input_state)
        trackpad = findViewById(R.id.trackpad)
        padFrame = findViewById(R.id.pad_frame)
        scrollStrip = findViewById(R.id.scroll_strip)
        auxGrid = findViewById(R.id.aux_grid)
        auxToggle = findViewById(R.id.aux_toggle)
        menuButton = findViewById(R.id.setup_menu)
        prefixButton = findViewById(R.id.tmux_prefix)
        panePrevious = findViewById(R.id.pane_previous)
        paneNext = findViewById(R.id.pane_next)
        speedLabel = findViewById(R.id.speed_label)
        sensitivity = findViewById(R.id.sensitivity)
        padButtons = findViewById(R.id.pad_buttons)
        val micBar = findViewById<View>(R.id.mic_bar)
        keyboardPanel = KeyboardPanel(this, prefs).apply {
            // Exchange both bars before layout, keeping controls clear of ongoing pad gestures.
            onPanelVisible = { shown -> micBar.visibility = if (shown) View.GONE else View.VISIBLE }
            id = R.id.keyboard_panel
            visibility = View.GONE
            enterEdit = { setEditing(true) }
            onTextCommitted = { sendKeyboardText(it) }
            onKey = { key, mods -> sendKeyboardKey(key, mods) }
            onBinding = { editor.finishComposition(); fire(it) }
            onEditBinding = { binding, save -> editControl(binding, save) }
        }
        findViewById<LinearLayout>(R.id.pad_container).addView(keyboardPanel,
            LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT))
        keyboardPanel.refreshPanel()
        findViewById<Button>(R.id.open_panel).setOnClickListener { keyboardPanel.togglePanel() }
        findViewById<Button>(R.id.phone_keyboard).setOnClickListener { keyboardPanel.toggleKeyboard() }
        screens = mapOf(
            Screen.PAIR to findViewById(R.id.screen_pair),
            Screen.INPUT to findViewById(R.id.screen_input), Screen.AUDIO to findViewById(R.id.screen_audio),
            Screen.CLIPBOARD to findViewById(R.id.screen_clipboard), Screen.SETUP to findViewById(R.id.screen_setup),
        )

        migrateLayout()
        padButtons.configure(prefs, zoneSlots())
        padButtons.onBindingEdit = { binding, save -> editControl(binding, save) }
        padButtons.onLayoutChanged = { layoutPad() }
        padButtons.onEditingChanged = { on ->
            trackpad.setInputEnabled(!on)
            editing = on
            keyboardPanel.editing = on
            if (!on) updateModifiers()
            stopRepeat()
            if (on) { dx = 0f; dy = 0f; wheel.fill(0) }
            renderInput()
        }
        visual = prefs.getBoolean("visualization", true)
        spectrogram.seconds = prefs.getInt("spectrum_seconds", 10)

        findViewById<Button>(R.id.mute).setOnClickListener { toggleMute() }
        val choices = findViewById<LinearLayout>(R.id.sources)
        Streamer.SOURCES.indices.forEach { id ->
            choices.addView(android.widget.CheckBox(this).apply {
                text = Streamer.shortName(id)
                minHeight = dp(48)
                setOnClickListener {
                    val selected = selectedSources(prefs)
                    val next = if (id in selected) selected - id else selected + id
                    if (next.isEmpty() || prefs.getInt("port", 47225) + routes(next).values.max() > 65535) {
                        isChecked = !isChecked
                        Toast.makeText(context, "Keep one source enabled and check the PC port range.", Toast.LENGTH_SHORT).show()
                    } else {
                        prefs.edit().putString("sources_v2", next.joinToString(","))
                            .putInt("source_choice", if (next.size == 1) next.first() + 1 else 0).apply()
                        if (StreamService.streamers.isNotEmpty()) start() else renderSources()
                    }
                }
            })
        }

        sensitivity.max = 15
        sensitivity.progress = (prefs.getFloat("sensitivity", 1f) * 4 - 1).toInt().coerceIn(0, 15)
        speedLabel.text = getString(R.string.speed_label, prefs.getFloat("sensitivity", 1f))
        sensitivity.setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
            override fun onProgressChanged(seekBar: SeekBar?, value: Int, fromUser: Boolean) {
                val gain = (value + 1) / 4f
                prefs.edit().putFloat("sensitivity", gain).apply()
                speedLabel.text = getString(R.string.speed_label, gain)
            }
            override fun onStartTrackingTouch(seekBar: SeekBar?) {}
            override fun onStopTrackingTouch(seekBar: SeekBar?) {}
        })

        micDetails.setOnClickListener {
            if (editing) setEditing(false)
            showScreen(micDetailsScreen)
        }
        val toggleMic = View.OnClickListener {
            // A service transition may have happened since the last half-second tick.
            if (micAction.isActivated != StreamService.streamers.isNotEmpty()) {
                render()
            } else if (StreamService.streamers.isNotEmpty()) {
                stop()
            } else if (!audioConfigured()) {
                if (editing) setEditing(false)
                showScreen(Screen.SETUP)
            } else {
                prefs.edit().putBoolean(StreamService.PREF_VOICE_ENABLED, true)
                    .remove(StreamService.PREF_ACCESS_DENIED).apply()
                start()
            }
        }
        micAction.setOnClickListener(toggleMic)
        toggle.setOnClickListener(toggleMic)
        findViewById<Button>(R.id.health).setOnClickListener { doctor(true) }
        findViewById<Button>(R.id.details).setOnClickListener { showHealth() }
        vizToggle.setOnClickListener {
            visual = !visual
            prefs.edit().putBoolean("visualization", visual).apply()
            render()
        }
        vizSource.setOnClickListener { cycleVisualized() }
        vizScale.setOnClickListener {
            AlertDialog.Builder(this)
                .setTitle(R.string.visualizer_label)
                .setItems(arrayOf("5 s", "10 s", "30 s", "60 s")) { _, i ->
                    spectrogram.seconds = intArrayOf(5, 10, 30, 60)[i]
                    prefs.edit().putInt("spectrum_seconds", spectrogram.seconds).apply()
                    render()
                }.show()
        }

        pasteMethod.adapter = ArrayAdapter(this, android.R.layout.simple_spinner_dropdown_item, ClipboardFrame.METHODS)
        pasteMethod.setSelection(prefs.getInt("paste_method", 0).coerceIn(ClipboardFrame.METHODS.indices))
        pasteMethod.onItemSelectedListener = object : AdapterView.OnItemSelectedListener {
            override fun onItemSelected(parent: AdapterView<*>?, view: View?, position: Int, id: Long) {
                prefs.edit().putInt("paste_method", position).apply()
            }
            override fun onNothingSelected(parent: AdapterView<*>?) {}
        }
        findViewById<Button>(R.id.send_clipboard).setOnClickListener { sendClipboardNow() }

        for (id in listOf(R.id.audio_back, R.id.clipboard_back, R.id.setup_back)) findViewById<Button>(id).setOnClickListener { showScreen(Screen.INPUT) }
        findViewById<Button>(R.id.pair_start).setOnClickListener { beginPairing() }
        findViewById<Button>(R.id.pair_manual).setOnClickListener { showScreen(Screen.SETUP) }
        findViewById<Button>(R.id.setup_scan).setOnClickListener { beginPairing() }
        findViewById<Button>(R.id.setup_save).setOnClickListener { saveSetup() }
        findViewById<Button>(R.id.setup_input_toggle).setOnClickListener {
            val expand = findViewById<View>(R.id.setup_input_fields).visibility != View.VISIBLE
            showInputFields(expand)
            if (expand) inputHost.post {
                inputHost.requestRectangleOnScreen(android.graphics.Rect(0, 0, inputHost.width, inputHost.height + dp(52)))
            }
        }
        findViewById<Button>(R.id.setup_use_host).setOnClickListener {
            val address = if (StreamService.streamers.isEmpty()) host.text.toString().trim() else savedHost()
            if (address.isEmpty()) setupError(host, R.string.setup_host_required)
            else {
                inputHost.setText(address)
                inputHost.error = null
            }
        }

        bindDeck()
        buildAux()
        trackpad.listener = padListener
        trackpad.externalZoneViews = true
        trackpad.drawZoneNotches = false
        padFrame.addOnLayoutChangeListener { _, l, t, r, b, ol, ot, or, ob ->
            if (r - l != or - ol || b - t != ob - ot) padFrame.post { layoutPad() }
        }
        renderKeys()

        // A rotation keeps the live TLS session: rebind its callback to this activity.
        val previous = lastNonConfigurationInstance as? Retained
        previous?.input?.let { retained ->
            input = retained
            val generation = ++inputGeneration
            retained.report = reporter(generation)
            connecting = !retained.connected
        }

        screen = savedInstanceState?.getString(STATE_SCREEN)?.let { s -> Screen.values().firstOrNull { it.name == s } }
            ?.takeUnless { it == Screen.PAIR && hasProfile() }
            ?: if (hasProfile()) Screen.INPUT else Screen.PAIR
        editing = savedInstanceState?.getBoolean(STATE_EDITING) ?: false
        setAux(savedInstanceState?.getBoolean(STATE_AUX) ?: false)
        showScreen(screen)
        if (screen == Screen.SETUP) previous?.draft?.let { draft ->
            for ((field, value) in draft) findViewById<EditText>(field).setText(value)
            showInputFields(previous.expanded)
            draft.clear()
        }
        setEditing(editing)
        if (savedInstanceState?.getBoolean(STATE_KEYBOARD) == true && screen == Screen.INPUT)
            keyboardPanel.post { keyboardPanel.showKeyboard() }
    }

    // ---------------------------------------------------------- lifecycle

    override fun onResume() {
        super.onResume()
        findViewById<View>(R.id.legacy_warning).visibility = if (runCatching {
            packageManager.getApplicationInfo("dev.shayna.voiceportal", 0).enabled
        }.getOrDefault(false)) View.VISIBLE else View.GONE
        pairingOpen = false
        visible = true
        getSystemService(ClipboardManager::class.java).addPrimaryClipChangedListener(clipboardListener)
        if (StreamService.streamers.isEmpty()) {
            healthGeneration++
            results = emptyList(); checkedAt = 0
        }
        nextHealth = 0
        handler.post(tick)
        connectInput()
        autoStartVoice()
        applyImmersive()
    }

    override fun onPause() {
        visible = false
        handler.removeCallbacks(tick)
        handler.removeCallbacks(motion); motionPosted = false
        stopRepeat()
        getSystemService(ClipboardManager::class.java).removePrimaryClipChangedListener(clipboardListener)
        spectrogram.watch(null)
        // A rotation hands the session to the next activity instead of reconnecting.
        if (!isChangingConfigurations) disconnectInput()
        super.onPause()
    }

    // Retain drafts only in memory across rotation. Never put credentials in the instance-state Bundle.
    private class Retained(
        val input: InputConnection?,
        val draft: MutableMap<Int, String>?,
        val expanded: Boolean,
    )

    override fun onRetainNonConfigurationInstance(): Any? {
        if (!isChangingConfigurations) return null
        val draft = if (screen == Screen.SETUP)
            setupFields().associateTo(mutableMapOf()) { it.id to it.text.toString() }
        else null
        return Retained(input, draft, findViewById<View>(R.id.setup_input_fields).visibility == View.VISIBLE)
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putString(STATE_SCREEN, screen.name)
        outState.putBoolean(STATE_EDITING, editing)
        outState.putBoolean(STATE_AUX, auxOpen)
        outState.putBoolean(STATE_KEYBOARD, keyboardPanel.isKeyboardVisible)
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) { refreshClipboardState(); applyImmersive() }
        // One-shot modifiers must not survive the shade or a dialog; the session itself stays up.
        else if (modifiers != 0) { modifiers = 0; updateModifiers() }
    }

    @Deprecated("Activity back handling; targetSdk 34 without OnBackInvokedCallback opt-in")
    override fun onBackPressed() {
        when {
            editing -> setEditing(false)
            screen != Screen.INPUT -> showScreen(Screen.INPUT)
            auxOpen -> setAux(false)
            else -> super.onBackPressed()
        }
    }

    // ---------------------------------------------------------- navigation

    private fun showScreen(next: Screen) {
        if (screen == Screen.SETUP && next != Screen.SETUP) {
            getSystemService(android.view.inputmethod.InputMethodManager::class.java)
                .hideSoftInputFromWindow(host.windowToken, 0)
            for (field in setupFields()) field.setText("")
        }
        screen = next
        screens.forEach { (s, v) -> v.visibility = if (s == next) View.VISIBLE else View.GONE }
        if (next != Screen.INPUT) stopRepeat()
        if (next != Screen.INPUT) keyboardPanel.hideKeyboard()
        if (next == Screen.SETUP) fillSetupFields()
        if (next == Screen.CLIPBOARD) refreshClipboardState() else clipText = null
        applyImmersive()
        render()
    }

    private fun showMenu() {
        val sheet = AlertDialog.Builder(this)
            .setTitle("GRUVE")
            .setItems(arrayOf("Audio", "Clipboard", "Computers", "Edit keys", "Panel layout"), null)
            .setNegativeButton("Close", null).show()
        sheet.listView.setOnItemClickListener { _, _, item, _ ->
                if (item != 4) sheet.dismiss()
                when (item) {
                    0 -> showScreen(Screen.AUDIO)
                    1 -> showScreen(Screen.CLIPBOARD)
                    2 -> showScreen(Screen.SETUP)
                    3 -> setEditing(true)
                    4 -> keyboardPanel.showPanelEditor()
                }
        }
        sheet.window?.setGravity(android.view.Gravity.BOTTOM)
    }

    /** Landscape INPUT is a full-screen trackpad; every other screen keeps the system bars. */
    private fun applyImmersive() {
        val immersive = landscape && screen == Screen.INPUT
        if (Build.VERSION.SDK_INT >= 30) {
            val c = window.insetsController ?: return
            if (immersive) {
                c.systemBarsBehavior = WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
                c.hide(WindowInsets.Type.systemBars())
            } else c.show(WindowInsets.Type.systemBars())
        } else {
            @Suppress("DEPRECATION")
            window.decorView.systemUiVisibility = if (immersive) {
                View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY or View.SYSTEM_UI_FLAG_FULLSCREEN or View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
            } else 0
        }
    }

    private fun setEditing(on: Boolean) {
        // Release held drags before the editor gate starts suppressing desktop input.
        trackpad.setInputEnabled(!on)
        editing = on
        stopRepeat()
        if (on) {
            dx = 0f; dy = 0f; wheel.fill(0)
            setAux(false)
            keyboardPanel.hideKeyboard()
        }
        padButtons.setEditing(on)
        renderInput()
    }

    private fun setAux(open: Boolean) {
        auxOpen = open
        auxGrid.visibility = if (open) View.VISIBLE else View.GONE
        auxToggle.isSelected = open
        auxToggle.setTextColor(getColor(if (open) R.color.accent else R.color.text))
    }

    // ------------------------------------------------------------- audio

    private fun audioConfigured(): Boolean {
        val portNum = prefs.getInt("port", 47225)
        val span = routes(selectedSources(prefs)).values.max()
        return savedHost().isNotBlank() && portNum in 1..65535 - span && savedPin() != null &&
            prefs.getString("token", "").orEmpty().toByteArray(Charsets.UTF_8).size in 1..32
    }

    private fun autoStartVoice(requestPermission: Boolean = false) {
        if (!prefs.getBoolean(StreamService.PREF_VOICE_ENABLED, true) || StreamService.streamers.isNotEmpty() || !audioConfigured()) return
        if (!requestPermission && checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) return
        start(requestPermission, automatic = true)
    }

    private fun start(requestPermission: Boolean = true, automatic: Boolean = false) {
        if (automatic && StreamService.streamers.isNotEmpty()) return
        val needed = mutableListOf(Manifest.permission.RECORD_AUDIO)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) needed += Manifest.permission.POST_NOTIFICATIONS
        val missing = needed.filter { checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED }
        if (requestPermission && missing.isNotEmpty()) {
            requestPermissions(missing.toTypedArray(), 1)
            return
        }
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) return

        val h = savedHost()
        val portNum = prefs.getInt("port", 47225)
        // "All sources" uses one port per source, base..base+SOURCES.size-1.
        val span = routes(selectedSources(prefs)).values.max()
        val pin = savedPin()
        if (h.isBlank() || portNum !in 1..65535 || portNum + span > 65535 || pin == null) {
            Toast.makeText(this, R.string.need_setup, Toast.LENGTH_SHORT).show()
            showScreen(Screen.SETUP)
            return
        }
        val t = prefs.getString("token", "").orEmpty()
        if (t.toByteArray(Charsets.UTF_8).size !in 1..32) {
            Toast.makeText(this, R.string.bad_token, Toast.LENGTH_SHORT).show()
            showScreen(Screen.SETUP)
            return
        }

        val intent = Intent(this, StreamService::class.java)
            .setAction(StreamService.ACTION_START)
            .putExtra(StreamService.EXTRA_AUTOMATIC, automatic)
            .putExtra(StreamService.EXTRA_HOST, h)
            .putExtra(StreamService.EXTRA_PORT, portNum)
            .putExtra(StreamService.EXTRA_TOKEN, t)
            .putExtra(StreamService.EXTRA_PIN, pin)
        healthGeneration++
        results = emptyList(); checkedAt = 0; nextHealth = 0
        startForegroundService(intent)
        render()
    }

    private fun stop() {
        prefs.edit().putBoolean(StreamService.PREF_VOICE_ENABLED, false).apply()
        startService(Intent(this, StreamService::class.java).setAction(StreamService.ACTION_STOP))
        healthGeneration++
        results = emptyList(); checkedAt = 0
        render()
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode == 1 && checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) {
            autoStartVoice()
        } else if (requestCode == 1) {
            Toast.makeText(this, R.string.need_mic, Toast.LENGTH_LONG).show()
        }
    }

    // ------------------------------------------------------------- doctor

    private fun doctor(show: Boolean) {
        if (healthBusy) return
        val targets = try {
            val streams = StreamService.streamers
            if (streams.isNotEmpty()) {
                streams.map { Doctor.Target(it.name, it.host, it.port, it.token, it.pin, it.udpPort, it.lastSequence, it.error) }
            } else {
                // One cheap probe of the base port: enough for input/clipboard state.
                val (h, p) = endpoint()
                val pin = savedPin() ?: throw IllegalArgumentException(getString(R.string.need_setup))
                val t = prefs.getString("token", "").orEmpty()
                require(t.toByteArray(Charsets.UTF_8).size in 1..32) { getString(R.string.bad_token) }
                listOf(Doctor.Target("MIC", h, p, t, pin))
            }
        } catch (e: Exception) {
            if (show) Toast.makeText(this, e.message ?: getString(R.string.bad_address), Toast.LENGTH_SHORT).show()
            return
        }
        healthBusy = true
        nextHealth = SystemClock.elapsedRealtime() + 5000
        val generation = healthGeneration
        val captured = StreamService.streamers
        val startedAt = SystemClock.elapsedRealtime()
        Thread({
            val pool = Executors.newFixedThreadPool(targets.size.coerceIn(1, 5))
            val answer = try {
                pool.invokeAll(targets.mapIndexed { index, target ->
                    java.util.concurrent.Callable {
                        val result = Doctor.check(target)
                        // Report the base reply to its capture as soon as it arrives.
                        // An input-only save invalidates the UI, not this mic check.
                        if (index == 0 && captured.isNotEmpty()) handler.post {
                            captured.first().access.observe(result.accessStatus, SystemClock.elapsedRealtime())
                        }
                        result
                    }
                }).map { it.get() }
            } finally { pool.shutdown() }
            handler.post {
                healthBusy = false
                if (generation != healthGeneration || captured !== StreamService.streamers) {
                    nextHealth = 0
                    return@post
                }
                results = answer
                checkedAt = startedAt
                if (visible) { render(); if (show) showHealth() }
            }
        }, "voiceportal-doctor").start()
    }

    private fun showHealth() {
        val body = TextView(this).apply {
            val age = SystemClock.elapsedRealtime() - checkedAt
            text = if (results.isEmpty()) "No result yet. Tap Check PC health."
                else if (age > HEALTH_FRESH_MS) "PC check expired. Tap Check PC health to refresh."
                else results.joinToString("\n\n") { "${it.name} · port ${it.port}\n${it.detail}" }
            textSize = 12f; setTextColor(Color.LTGRAY); setTextIsSelectable(true); setPadding(dp(12), 0, dp(12), 0)
        }
        AlertDialog.Builder(this)
            .setTitle("PC health snapshot")
            .setView(ScrollView(this).apply { addView(body) })
            .setPositiveButton("Close", null).show()
    }

    /** The base port's result, which carries the PC's input/clipboard flags. */
    private fun baseHealth(): Doctor.Result? {
        val base = prefs.getInt("port", 47225)
        return results.firstOrNull { it.port == base } ?: results.firstOrNull()
    }

    // ---------------------------------------------------------- clipboard

    private fun refreshClipboardState() {
        clipText = if (screen == Screen.CLIPBOARD && hasWindowFocus()) ClipboardActions.readClipboard(this) else null
        renderClipboard()
    }

    private fun renderClipboard() {
        val pc = baseHealth()?.pc
        val pcOff = if (pc != null && !pc.clipboardEnabled) getString(R.string.clip_pc_off) else ""
        clipState.text = when {
            !hasWindowFocus() -> getString(R.string.clip_focus_hint) + pcOff
            clipText.isNullOrEmpty() -> getString(R.string.clip_empty) + pcOff
            else -> getString(R.string.clip_preview, clipText!!.length, clipText!!.replace('\n', ' ').take(80)) + pcOff
        }
    }

    private fun sendClipboardNow() {
        val (h, portNum) = try { endpoint() } catch (_: Exception) {
            Toast.makeText(this, R.string.need_setup, Toast.LENGTH_SHORT).show(); showScreen(Screen.SETUP); return
        }
        val pin = savedPin() ?: run { Toast.makeText(this, R.string.need_setup, Toast.LENGTH_SHORT).show(); showScreen(Screen.SETUP); return }
        val t = prefs.getString("token", "").orEmpty()
        if (t.toByteArray(Charsets.UTF_8).size !in 1..32) {
            Toast.makeText(this, R.string.bad_token, Toast.LENGTH_SHORT).show()
            return
        }
        ClipboardActions.sendCurrent(this, h, portNum, t, pasteMethod.selectedItemPosition, pin)
    }

    // -------------------------------------------------------------- setup

    private fun setupFields() = listOf(host, port, token, serverPin, inputHost, inputPort, inputToken)

    private fun showInputFields(expanded: Boolean) {
        findViewById<View>(R.id.setup_input_fields).visibility = if (expanded) View.VISIBLE else View.GONE
        findViewById<Button>(R.id.setup_input_toggle).setText(
            if (expanded) R.string.setup_input_collapse else R.string.setup_input_expand
        )
    }

    private fun setupError(field: EditText, message: Int, vararg args: Any) {
        if (field === inputHost || field === inputPort || field === inputToken) showInputFields(true)
        field.requestFocus()
        field.error = getString(message, *args)
        field.post { field.requestRectangleOnScreen(android.graphics.Rect(0, 0, field.width, field.height)) }
    }

    private fun hasProfile() = !prefs.getString("token", "").isNullOrEmpty() ||
        !prefs.getString("input_token", "").isNullOrEmpty()

    private fun beginPairing() {
        if (StreamService.streamers.isNotEmpty()) {
            Toast.makeText(this, "Stop the mic before pairing another PC.", Toast.LENGTH_LONG).show()
            return
        }
        fun scan() {
            if (pairingOpen) return
            pairingOpen = true
            startActivityForResult(Intent(this, PairActivity::class.java), REQUEST_PAIR)
        }
        Computers(prefs).remember()
        scan()
    }

    @Deprecated("Framework activity result")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode != REQUEST_PAIR || resultCode != RESULT_OK) return
        val computers = Computers(prefs)
        var name = savedHost()
        var index = 2
        while (name in computers.names) name = "${savedHost()} ${index++}"
        computers.remember(name)
        disconnectInput()
        healthGeneration++
        results = emptyList(); checkedAt = 0; nextHealth = 0
        showScreen(Screen.INPUT)
    }

    /** Refill on entry. A rotation restores the in-memory draft after this step. */
    private fun fillSetupFields() {
        val computers = Computers(prefs)
        computers.remember()
        findViewById<EditText>(R.id.computer_name).setText(computers.current)
        val list = findViewById<LinearLayout>(R.id.computers)
        list.removeAllViews()
        for (name in computers.names) list.addView(Button(this).apply {
            text = if (name == computers.current) "✓  $name" else name
            isAllCaps = false
            minHeight = dp(48)
            setOnClickListener {
                if (StreamService.streamers.isNotEmpty()) {
                    Toast.makeText(context, "Stop the mic before switching computers.", Toast.LENGTH_SHORT).show()
                } else {
                    disconnectInput()
                    computers.select(name)
                    healthGeneration++
                    results = emptyList()
                    checkedAt = 0
                    nextHealth = 0
                    showScreen(Screen.INPUT)
                    connectInput()
                }
            }
        })
        val phoneId = prefs.savedPhoneId()
        findViewById<TextView>(R.id.setup_phone_id).apply {
            visibility = if (phoneId == null) View.GONE else View.VISIBLE
            text = phoneId?.let { getString(R.string.phone_id, it) }
        }
        host.setText(prefs.getString("host", ""))
        port.setText(prefs.getInt("port", 47225).toString())
        token.setText(prefs.getString("token", ""))
        serverPin.setText(prefs.getString("server_pin", ""))
        inputToken.setText(prefs.getString("input_token", ""))
        // Older input profiles without a separate address used the microphone host.
        val legacyHost = if (inputToken.text.isNotEmpty()) savedHost() else ""
        inputHost.setText(prefs.getString("input_host", legacyHost))
        inputPort.setText(prefs.getInt("input_port", 47230).toString())
        showInputFields(inputToken.text.isNotEmpty())
        for (field in setupFields()) field.error = null
    }

    private fun saveSetup(confirmedRemoval: String? = null) {
        for (field in setupFields()) field.error = null
        val streaming = StreamService.streamers.isNotEmpty()
        val savedToken = prefs.getString("token", "").orEmpty()
        val audio = if (streaming) savedToken else token.text.toString().trim()
        val remote = inputToken.text.toString().trim()
        if (inputToken.text.isNotEmpty() && remote.isEmpty()) return setupError(inputToken, R.string.setup_blank_token)
        val changes = prefs.edit()
        // A stream may start while Setup is open. Ignore locked audio drafts entirely.
        if (!streaming) {
            val h = host.text.toString().trim()
            val p = port.text.toString().toIntOrNull() ?: 0
            if (h.isBlank()) return setupError(host, R.string.setup_host_required)
            if (p !in 1..65535) return setupError(port, R.string.setup_bad_port)
            val maxBase = 65536 - Streamer.SOURCES.size
            if (audio.isNotEmpty() && selectedSources(prefs).size > 1 && p > maxBase)
                return setupError(port, R.string.setup_port_range, maxBase)
            if (token.text.isNotEmpty() && audio.isEmpty()) return setupError(token, R.string.setup_blank_token)
            if (audio.toByteArray(Charsets.UTF_8).size > 32) return setupError(token, R.string.setup_long_token)
            val disconnect = audio.isEmpty() && remote.isEmpty()
            if (disconnect && savedToken.isEmpty() && prefs.getString("input_token", "").isNullOrEmpty())
                return setupError(token, R.string.setup_need_token)
            val pinText = serverPin.text.toString().trim()
            val pin = if (disconnect && pinText.isEmpty()) "" else try {
                PinnedTls.normalizePin(pinText)
            } catch (_: javax.net.ssl.SSLPeerUnverifiedException) {
                return setupError(serverPin, R.string.setup_bad_pin)
            }
            if (h != savedHost() || p != prefs.getInt("port", 47225) || audio != savedToken || pin != savedPin())
                changes.remove(StreamService.PREF_ACCESS_DENIED)
            changes.putString("host", h).putInt("port", p).putString("token", audio).putString("server_pin", pin)
        }
        val ih = inputHost.text.toString().trim()
        val ip = inputPort.text.toString().toIntOrNull() ?: 0
        if (remote.isNotEmpty()) {
            if (ih.isEmpty()) return setupError(inputHost, R.string.setup_input_required)
            if (ip !in 1..65535) return setupError(inputPort, R.string.bad_input_port)
            if (!remote.matches(HEX32)) return setupError(inputToken, R.string.bad_input_token)
            if (remote == audio) return setupError(inputToken, R.string.setup_distinct)
        }
        val previous = if (audio != savedToken) pairedPhoneId(savedToken) else null
        if (previous != null && previous != confirmedRemoval) {
            // Re-read and validate on confirmation. Rotation or dismissal leaves the ID in place.
            AlertDialog.Builder(this)
                .setTitle(R.string.phone_changed)
                .setMessage(getString(R.string.phone_remove, previous))
                .setNegativeButton(android.R.string.cancel, null)
                .setPositiveButton(R.string.setup_save) { _, _ -> saveSetup(previous) }
                .show()
            return
        }
        if (ip in 1..65535) changes.putInt("input_port", ip)
        val name = findViewById<EditText>(R.id.computer_name).text.toString().trim()
            .ifBlank { host.text.toString().trim() }
        val computers = Computers(prefs)
        if (name != computers.current && name in computers.names) {
            findViewById<EditText>(R.id.computer_name).error = "Choose a different name"
            return
        }
        changes.putString("input_host", ih).putString("input_token", remote).apply()
        computers.remember(name)
        healthGeneration++
        results = emptyList(); checkedAt = 0; nextHealth = 0
        disconnectInput()
        connectInput()
        Toast.makeText(this, R.string.setup_saved, Toast.LENGTH_SHORT).show()
        showScreen(Screen.INPUT)
        autoStartVoice(requestPermission = true)
    }

    private fun savedHost() = prefs.getString("host", "").orEmpty().trim()
    private fun savedPin(): String? = runCatching { PinnedTls.normalizePin(prefs.getString("server_pin", "").orEmpty()) }.getOrNull()

    private fun endpoint(): Pair<String, Int> {
        val h = savedHost()
        val p = prefs.getInt("port", 47225)
        if (h.isBlank() || p !in 1..65535) throw IllegalArgumentException(getString(R.string.bad_address))
        return h to p
    }

    // ------------------------------------------------------------- input

    private fun inputConfigured(): Boolean {
        val h = prefs.getString("input_host", prefs.getString("host", "")).orEmpty().trim()
        return h.isNotBlank() && prefs.getInt("input_port", 47230) in 1..65535 && prefs.getString("input_token", "").orEmpty().matches(HEX32)
    }

    private fun reporter(generation: Int): (Boolean, String) -> Unit = { connected, message ->
        handler.post {
            if (generation != inputGeneration) return@post
            connecting = !connected
            lastInputFailure = if (connected) "" else message
            if (!connected) {
                modifiers = 0; dx = 0f; dy = 0f; wheel.fill(0)
                handler.removeCallbacks(motion); motionPosted = false
                stopRepeat(); updateModifiers()
            }
            renderInput()
        }
    }

    private fun connectInput() {
        if (!visible || input != null || !inputConfigured()) { renderInput(); return }
        val pin = savedPin() ?: run { renderInput(); return }
        val generation = ++inputGeneration
        lastInputFailure = ""
        connecting = true
        val link = InputConnection(pin, reporter(generation))
        input = link
        link.start(
            prefs.getString("input_host", prefs.getString("host", "")).orEmpty().trim(),
            prefs.getInt("input_port", 47230),
            prefs.getString("input_token", "").orEmpty(),
        )
        renderInput()
    }

    private fun disconnectInput() {
        inputGeneration++
        input?.close()
        input = null
        connecting = false
        modifiers = 0; dx = 0f; dy = 0f
        handler.removeCallbacks(motion); motionPosted = false; wheel.fill(0)
        stopRepeat(); updateModifiers(); renderInput()
    }

    private fun renderInput() {
        val connected = input?.connected == true
        val configured = inputConfigured()
        inputState.text = when {
            editing -> getString(R.string.state_editing)
            connected -> getString(R.string.state_connected)
            !configured -> getString(R.string.state_unconfigured)
            savedPin() == null -> getString(R.string.state_no_pin)
            connecting -> lastInputFailure.ifEmpty { getString(R.string.input_unknown) }
            else -> getString(R.string.state_disconnected)
        }
        inputState.setTextColor(getColor(when {
            editing -> R.color.accent
            connected -> R.color.text_faint
            !configured -> R.color.text_dim
            else -> R.color.warn
        }))
        // The menu carries the connection dot, or becomes Done while editing.
        if (editing) {
            menuButton.text = getString(R.string.done)
            menuButton.setTextColor(getColor(R.color.accent))
            menuButton.setTextSize(TypedValue.COMPLEX_UNIT_PX, resources.getDimension(R.dimen.key_text))
        } else {
            val dot = getColor(when { connected -> R.color.accent; !configured -> R.color.text_faint; else -> R.color.warn })
            val label = getString(R.string.menu) + " ●"
            menuButton.text = SpannableString(label).apply { setSpan(ForegroundColorSpan(dot), label.length - 1, label.length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE) }
            menuButton.setTextColor(getColor(R.color.text))
            menuButton.setTextSize(TypedValue.COMPLEX_UNIT_PX, resources.getDimension(R.dimen.menu_text))
        }
    }

    private fun hintDisconnected() {
        if (SystemClock.elapsedRealtime() - lastHintAt < 4000) return
        lastHintAt = SystemClock.elapsedRealtime()
        val hint = when {
            !inputConfigured() || savedPin() == null -> getString(R.string.hint_disconnected)
            connecting -> lastInputFailure.ifEmpty { getString(R.string.input_unknown) }
            else -> getString(R.string.input_unknown)
        }
        Toast.makeText(this, hint, Toast.LENGTH_SHORT).show()
    }

    /**
     * Sends accumulated motion first, then scroll clicks, only while the
     * transport has room; whatever does not fit stays accumulated. True while
     * something is still waiting.
     */
    private fun pump(): Boolean {
        val link = input
        if (link == null || !link.connected) { dx = 0f; dy = 0f; wheel.fill(0); return false }
        while (true) {
            val x = dx.toInt().coerceIn(-2048, 2048); val y = dy.toInt().coerceIn(-2048, 2048)
            if (x != 0 || y != 0) {
                if (!link.trySend(PortalProtocol.MOVE, PortalProtocol.move(x, y))) break
                dx -= x; dy -= y
                continue
            }
            val b = (4..7).firstOrNull { wheel[it] > 0 } ?: break
            if (!link.trySend(PortalProtocol.BUTTON, byteArrayOf(b.toByte(), 2))) break
            wheel[b]--
        }
        return dx.toInt() != 0 || dy.toInt() != 0 || wheel.any { it > 0 }
    }

    /** Clicks and keys must land where the pointer already is: queue pending motion ahead of them. */
    private fun flushMotion() {
        val x = dx.toInt().coerceIn(-2048, 2048); val y = dy.toInt().coerceIn(-2048, 2048)
        if (x == 0 && y == 0) return
        dx -= x; dy -= y
        input?.send(PortalProtocol.MOVE, PortalProtocol.move(x, y))
    }

    private fun click(b: Int, action: Int) {
        flushMotion()
        input?.send(PortalProtocol.BUTTON, byteArrayOf(b.toByte(), action.toByte()))
    }

    private fun scheduleMotion() {
        if (!motionPosted) { motionPosted = true; handler.post(motion) }
    }

    private val padListener = object : ThumbPad.Listener {
        override fun connected() = input?.connected == true
        override fun onDisconnectedTouch() = hintDisconnected()
        override fun onMove(dx: Float, dy: Float) {
            if (editing) return
            val gain = prefs.getFloat("sensitivity", 1f)
            this@MainActivity.dx += dx * gain; this@MainActivity.dy += dy * gain
            scheduleMotion()
        }
        override fun onButton(button: Int, action: Int) {
            if (editing) return
            if (button in 4..7) {
                // Opposite directions cancel instead of queueing both ways.
                val opposite = when (button) { 4 -> 5; 5 -> 4; 6 -> 7; else -> 6 }
                if (wheel[opposite] > 0) wheel[opposite]-- else wheel[button] = (wheel[button] + 1).coerceAtMost(WHEEL_CAP)
                scheduleMotion()
            } else click(button, action)
        }
        override fun onZoneTap(zone: Int) {
            if (!editing) padButtons.currentButtons.getOrNull(zone)?.let { fire(it.slot) }
        }
        override fun onZoneLongPress(zone: Int) {
            setEditing(true)
            padButtons.selectZone(zone)
        }
        override fun onPaneSwipe(next: Boolean) { if (!editing) fire(paneSlots()[if (next) 1 else 0]) }
        override fun onZonePress(zone: Int, pressed: Boolean) { padButtons.setZonePressed(zone, pressed) }
    }

    /** Resolve the entire definition before enqueueing anything; broken presets never partly run. */
    private fun fire(slot: Slot) {
        if (editing) return
        try {
            val steps = bindingLibrary.expand(slot.steps)
            val commands = ArrayList<InputConnection.Command>()
            var armed = modifiers
            val local = mutableListOf<() -> Unit>()
            for (step in steps) {
                when (step) {
                    is BindingStep.Modifier -> armed = armed xor step.mask
                    BindingStep.Keyboard -> local.add { keyboardPanel.toggleKeyboard() }
                    is BindingStep.Local -> local.add {
                        when (step) {
                            BindingStep.Local.AUX -> setAux(true)
                            BindingStep.Local.MENU -> showMenu()
                            BindingStep.Local.PANEL -> keyboardPanel.openPanel()
                            BindingStep.Local.MUTE -> toggleMute()
                            BindingStep.Local.TYPE -> keyboardPanel.showKeyboard()
                            else -> showMenu()
                        }
                    }
                    is BindingStep.Key -> {
                        commands += InputConnection.Command(PortalProtocol.KEY,
                            PortalProtocol.chord(step.key, step.mods or armed, step.mode.wire))
                        armed = 0
                    }
                    is BindingStep.Text -> {
                        commands += InputConnection.Command(PortalProtocol.TEXT, PortalProtocol.text(step.value))
                        armed = 0
                    }
                    is BindingStep.Action -> {
                        commands += InputConnection.Command(PortalProtocol.ACTION, PortalProtocol.action(step.name))
                        armed = 0
                    }
                    is BindingStep.Pointer -> {
                        val action = when (step.mode) { KeyMode.TAP -> 2; KeyMode.PRESS -> 1; KeyMode.RELEASE -> 0 }
                        commands += InputConnection.Command(PortalProtocol.BUTTON, byteArrayOf(step.button.toByte(), action.toByte()))
                        armed = 0
                    }
                    is BindingStep.Preset -> error("Unresolved preset: ${step.name}")
                    is BindingStep.Unknown -> error("Unknown action. Update the app or bind this button again.")
                }
            }
            if (commands.isNotEmpty()) {
                if (input?.connected != true) { hintDisconnected(); return }
                flushMotion()
                if (input?.sendSequence(commands) != true) {
                    Toast.makeText(this, "Input queue busy. Try the binding again.", Toast.LENGTH_SHORT).show()
                    return
                }
            }
            modifiers = armed
            updateModifiers()
            local.forEach { it() }
        } catch (e: Exception) {
            Toast.makeText(this, e.message ?: "Invalid binding", Toast.LENGTH_LONG).show()
        }
    }

    private fun sendKeyboardKey(key: Int, mods: Int): Boolean {
        if (editing) return false
        if (input?.connected != true) { hintDisconnected(); return false }
        val sent = sendChords(listOf(PortalProtocol.chord(key, mods or modifiers)))
        modifiers = 0; updateModifiers()
        return sent
    }

    private fun sendKeyboardText(text: String): Boolean {
        if (editing) return false
        if (input?.connected != true) { hintDisconnected(); return false }
        if (text.length == 1 && modifiers and (1 or 2 or 8) != 0) {
            KeyCatalog.characterKey(text[0])?.let { chord ->
                val sent = sendChords(listOf(PortalProtocol.chord(chord.first, chord.second or modifiers)))
                modifiers = 0; updateModifiers()
                return sent
            }
        }
        val basic = text.mapNotNull(KeyCatalog::characterKey)
        val sent = if (basic.size == text.length)
            sendChords(basic.map { PortalProtocol.chord(it.first, it.second) })
        else {
            flushMotion()
            input?.sendText(text) == true
        }
        modifiers = 0; updateModifiers()
        return sent
    }


    private fun sendChords(chords: List<ByteArray>): Boolean {
        flushMotion()
        return input?.sendBatch(chords) == true
    }


    // ------------------------------------------------------------- deck

    /**
     * Deck keys act on touch-down (waiting for the lift added the whole press to
     * every key). [action] may return a repeat action: arrows repeat while held.
     * The click listener serves accessibility services only; touch never reaches it.
     */
    @SuppressLint("ClickableViewAccessibility")
    private fun onPress(view: View, action: () -> (() -> Unit)?) {
        view.setOnTouchListener { v, e ->
            when (e.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    v.isPressed = true
                    action()?.let { startRepeat(it) }
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> { v.isPressed = false; stopRepeat() }
            }
            true
        }
        view.setOnClickListener { action() }
    }

    private fun startRepeat(again: () -> Unit) {
        repeating = again
        handler.removeCallbacks(repeat)
        handler.postDelayed(repeat, REPEAT_DELAY_MS)
    }

    private fun stopRepeat() {
        repeating = null
        handler.removeCallbacks(repeat)
    }

    private fun bindDeck() {
        fun bind(button: Button, default: Slot, action: (() -> Unit)? = null) {
            val key = "dock_" + resources.getResourceEntryName(button.id)
            var slot = prefs.getString(key, null)?.let { SlotCodec.decode(org.json.JSONObject(it)) }
            fun edit() {
                BindingEditor.show(this, slot ?: default, bindingLibrary, "Edit dock key", reset = default) {
                    slot = it
                    button.text = it.label
                    button.contentDescription = it.label
                    prefs.edit().putString(key, SlotCodec.encode(it).toString()).apply()
                }
            }
            slot?.let { button.text = it.label; button.contentDescription = it.label }
            button.setOnClickListener {
                if (editing) edit()
                else if (slot == null && action != null) action()
                else fire(slot ?: default)
            }
            button.setOnLongClickListener {
                if (editing) edit() else { setEditing(true); button.isSelected = true }
                true
            }
        }
        for ((id, key) in listOf(R.id.arrow_left to KEY_LEFT, R.id.arrow_down to KEY_DOWN,
            R.id.arrow_up to KEY_UP, R.id.arrow_right to KEY_RIGHT)) {
            val button = findViewById<Button>(id)
            bind(button, Slot(button.text.toString(), listOf(BindingStep.Key(key))))
        }
        fun preset(button: Button, pref: String, index: Int, value: () -> Slot) {
            button.setOnClickListener { if (editing) editSlot(pref, index) else fire(value()) }
            button.setOnLongClickListener {
                if (editing) editSlot(pref, index) else setEditing(true)
                true
            }
        }
        preset(prefixButton, PREFIX_SLOT, 0) { prefixSlot() }
        preset(panePrevious, PANE_SLOTS, 0) { paneSlots()[0] }
        preset(paneNext, PANE_SLOTS, 1) { paneSlots()[1] }
        bind(auxToggle, Slot("Aux", listOf(BindingStep.Local.AUX))) { setAux(!auxOpen) }
        menuButton.setOnClickListener { if (editing) setEditing(false) else showMenu() }
        for ((id, bit) in listOf(R.id.mod_ctrl to 1, R.id.mod_alt to 2, R.id.mod_shift to 4, R.id.mod_super to 8)) {
            val button = findViewById<Button>(id)
            bind(button, Slot(button.text.toString(), listOf(BindingStep.Modifier(bit))))
            modifierButtons += button to bit
        }
    }

    /** The Aux layer: 16 full-size keys over the pad, four rows of four. */
    private fun buildAux() {
        val gap = resources.getDimensionPixelSize(R.dimen.gap)
        auxGrid.removeAllViews(); auxButtons.clear()
        auxGrid.setPadding(gap, gap, gap, gap)
        for (r in 0..3) {
            val row = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
            for (c in 0..3) {
                val i = r * 4 + c
                val b = Button(this, null, 0, R.style.Key).apply { id = AUX_IDS[i] }
                onPress(b) {
                    val slot = auxSlots()[i]
                    if (editing || slot.steps.isEmpty()) editSlot(AUX_SLOTS, i) else fire(slot)
                    null
                }
                auxButtons += b
                row.addView(b, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 1f).apply { marginStart = if (c == 0) 0 else gap })
            }
            auxGrid.addView(row, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f).apply { topMargin = if (r == 0) 0 else gap })
        }
    }

    /** Fits the scroll strip and hands the movable buttons' exact bounds to ThumbPad. */
    private fun layoutPad() {
        val w = padFrame.width; val h = padFrame.height
        if (w == 0 || h == 0) return
        val g = resources.getDimensionPixelSize(R.dimen.gap)
        val stripW = resources.getDimensionPixelSize(R.dimen.strip_w)
        val cornerH = resources.getDimensionPixelSize(R.dimen.corner_h)
        val strip = if (landscape) null else RectF((w - g - stripW).toFloat(), (2 * g + cornerH).toFloat(), (w - g).toFloat(), (h - g).toFloat())
        scrollStrip.visibility = if (strip == null) View.GONE else View.VISIBLE
        if (strip != null) {
            val lp = scrollStrip.layoutParams
            val stripH = maxOf(0, h - 3 * g - cornerH)
            if (lp.height != stripH) { lp.height = stripH; scrollStrip.layoutParams = lp }
        }
        trackpad.updateZoneBounds(padButtons.zoneBounds(w, h), strip)
        if (Build.VERSION.SDK_INT >= 29) {
            val band = resources.getDimensionPixelSize(R.dimen.exclusion_h)
            val edge = resources.getDimensionPixelSize(R.dimen.exclusion_w)
            trackpad.systemGestureExclusionRects = listOf(
                if (strip != null) Rect(strip.left.toInt(), maxOf(strip.top.toInt(), strip.bottom.toInt() - band), w, strip.bottom.toInt())
                else Rect(w - edge, maxOf(0, (h - band) / 2), w, minOf(h, (h + band) / 2)),
            )
        }
    }

    private fun updateModifiers() {
        modifierButtons.forEach { (button, bit) ->
            val on = modifiers and bit != 0
            button.isSelected = on
            button.setTextColor(getColor(if (on) R.color.accent else R.color.text))
        }
        keyboardPanel.setModifiers(modifiers)
    }

    /** Labels for everything bindable, from the saved bindings. */
    private fun renderKeys() {
        val prefix = prefixSlot()
        prefixButton.text = prefix.label
        val panes = paneSlots()
        panePrevious.text = panes[0].label
        paneNext.text = panes[1].label
        trackpad.labels = padButtons.currentButtons.map { it.slot.label }
        auxSlots().forEachIndexed { i, s ->
            val b = auxButtons[i]
            b.text = s.label.ifEmpty { "+" }
            b.setTextColor(getColor(if (s.steps.isEmpty()) R.color.text_faint else R.color.text))
            b.contentDescription = if (s.steps.isEmpty()) "Empty aux key ${i + 1}; tap to bind" else "Aux key: ${s.label}"
        }
        updateModifiers()
    }

    // --------------------------------------------------------- bindings

    private fun defaultsFor(pref: String) = when (pref) {
        ZONE_SLOTS -> zoneDefaults
        PANE_SLOTS -> paneDefaults
        PREFIX_SLOT -> prefixDefault
        else -> auxDefaults
    }

    private fun loadSlots(pref: String, defaults: List<Slot>): List<Slot> {
        return try {
            val raw = prefs.getString(pref, null) ?: return defaults
            val a = JSONArray(raw)
            if (a.length() != defaults.size) return defaults
            defaults.indices.map { SlotCodec.decode(a.getJSONObject(it)) }
        } catch (_: Exception) { defaults }
    }

    private fun slotsJson(slots: List<Slot>): String {
        val a = JSONArray()
        slots.forEach { a.put(SlotCodec.encode(it)) }
        return a.toString()
    }

    private fun auxSlots() = loadSlots(AUX_SLOTS, auxDefaults)
    private fun zoneSlots() = loadSlots(ZONE_SLOTS, zoneDefaults)
    private fun paneSlots() = loadSlots(PANE_SLOTS, paneDefaults)
    private fun prefixSlot() = loadSlots(PREFIX_SLOT, prefixDefault)[0]

    /**
     * One-time move to the redesigned layout. Aux keys still at their old
     * default become the new Aux defaults; anything the user bound is kept.
     * Customised old pad buttons move into Aux (they would otherwise replace
     * core Esc/Tab/STT/Enter); only if Aux is full do they stay on the pad.
     */
    private fun migrateLayout() {
        if (prefs.getInt("layout_version", 1) >= LAYOUT_VERSION) return
        val aux = loadSlots(AUX_SLOTS, oldGridDefaults).toMutableList()
        val untouched = BooleanArray(aux.size) { aux[it] == oldGridDefaults[it] }
        for (i in aux.indices) if (untouched[i]) aux[i] = auxDefaults[i]
        val zones = zoneDefaults.toMutableList()
        loadSlots(ZONE_SLOTS, oldZoneDefaults).forEachIndexed { i, z ->
            if (z == oldZoneDefaults[i] || z.steps.isEmpty()) return@forEachIndexed
            val free = (aux.indices.reversed()).firstOrNull { untouched[it] }
            if (free != null) { aux[free] = z; untouched[free] = false } else zones[i] = z
        }
        prefs.edit()
            .putString(AUX_SLOTS, slotsJson(aux))
            .putString(ZONE_SLOTS, slotsJson(zones))
            .putInt("layout_version", LAYOUT_VERSION)
            .apply()
    }


    /** All deck, keyboard and movable-pad bindings share one editor. */
    private fun editSlot(pref: String, index: Int) {
        stopRepeat()
        val defaults = defaultsFor(pref)
        val slots = loadSlots(pref, defaults).toMutableList()
        val title = when (pref) {
            PANE_SLOTS -> if (index == 0) "Previous pane" else "Next pane"
            PREFIX_SLOT -> "tmux prefix"
            ZONE_SLOTS -> "Pad button ${index + 1}"
            else -> "Aux key ${index + 1}"
        }
        BindingEditor.show(this, slots[index], bindingLibrary, title,
            keyOnly = pref == PREFIX_SLOT, reset = defaults[index]) { binding ->
            val prefixKey = binding.steps.singleOrNull() as? BindingStep.Key
            slots[index] = if (pref == PREFIX_SLOT && prefixKey != null)
                binding.copy(label = KeyCatalog.chordLabel(prefixKey.key, prefixKey.mods)) else binding
            prefs.edit().putString(pref, slotsJson(slots)).apply()
            renderKeys()
        }
    }

    private fun editControl(binding: Slot, save: (Slot) -> Unit) {
        stopRepeat()
        BindingEditor.show(this, binding, bindingLibrary, "Edit ${binding.label.ifBlank { "button" }}",
            save = save)
    }

    // ------------------------------------------------------------ render

    private fun render() {
        val streaming = StreamService.streamers.isNotEmpty()
        toggle.setText(if (streaming) R.string.stop else R.string.start)
        toggle.setBackgroundResource(if (streaming) R.drawable.border_button_danger else R.drawable.border_button_accent)
        toggle.setTextColor(getColor(if (streaming) R.color.danger else R.color.accent))
        for (v in listOf(host, port, token, serverPin)) v.isEnabled = !streaming
        setupNote.visibility = if (streaming) View.VISIBLE else View.GONE
        setupNote.setText(R.string.setup_note_streaming)

        renderStatus()
        if (screen == Screen.AUDIO) renderSources()
        renderVisualizer()
        renderClipboard()
        renderInput()
    }

    private fun toggleMute() {
        val muted = !prefs.getBoolean("muted", false)
        prefs.edit().putBoolean("muted", muted).apply()
        StreamService.streamers.forEach { it.muted = muted }
        render()
    }

    private fun renderStatus() {
        val capture = StreamService.streamers
        val age = checkedAt.takeIf { it != 0L }?.let { SystemClock.elapsedRealtime() - it }
        val state = micStatus(
            capture.isNotEmpty() || audioConfigured(), capture.size, capture.count { it.error != null },
            capture.count { it.lastSequence != null }, age, results.map { it.output },
        )
        val denied = state == MicStatus.OFF && prefs.getBoolean(StreamService.PREF_ACCESS_DENIED, false)
        val action = when (state) {
            MicStatus.SETUP -> "Set up"
            MicStatus.OFF -> if (denied) "Retry mic" else "Start mic"
            else -> "Stop mic"
        }
        val color = if (denied) R.color.danger else when (state) {
            MicStatus.LIVE -> R.color.accent
            MicStatus.FAILED, MicStatus.PARTIAL -> R.color.danger
            MicStatus.OFF, MicStatus.SETUP, MicStatus.STARTING, MicStatus.CHECKING -> R.color.text
            else -> R.color.warn
        }
        micIcon.setColorFilter(getColor(color))
        micTitle.setTextColor(getColor(color))
        micDetailsScreen = if (denied) Screen.SETUP else Screen.AUDIO
        micTitle.text = if (denied) "PC denied mic access" else state.title
        if (capture.isNotEmpty() && prefs.getBoolean("muted", false)) micTitle.text = "Muted · sending silence"
        micDetail.text = if (denied) "Open Setup ›" else state.detail
        micDetails.contentDescription = if (denied) "Microphone off. PC denied access. Open Setup"
            else "${state.title}. ${state.detail}. Open audio settings"
        if (micAction.text != action) micAction.text = action
        micAction.isActivated = capture.isNotEmpty()
        if (state == MicStatus.SETUP) toggle.text = action
        val idle = when {
            denied -> "PC denied access · Check Setup"
            state == MicStatus.OFF -> idleHealth(age, baseHealth()?.audioHealthy)
            else -> state.detail
        }
        val rate = if (capture.isEmpty()) "" else "%.1f kB/s · %d packets/s\n".format(
            capture.sumOf { it.uploadKB }, capture.sumOf { it.packetsPerSecond })
        status.text = rate + "${micTitle.text} · $idle" + (age?.let { " · checked ${it / 1000}s ago" } ?: "")
    }

    /** One line per capture source: phone source → port → PC source name → state. */
    private fun renderSources() {
        sourceTable.removeAllViews()
        fun line(text: String, color: Int) {
            sourceTable.addView(TextView(this).apply {
                this.text = text; textSize = 11f; typeface = android.graphics.Typeface.MONOSPACE
                setTextColor(color); setPadding(dp(2), dp(3), dp(2), dp(3))
            })
        }
        val base = prefs.getInt("port", 47225)
        val streams = StreamService.streamers
        val selected = selectedSources(prefs)
        val mapping = routes(selected, streams.associate { it.sourceId to it.port - base })
        val choices = findViewById<LinearLayout>(R.id.sources)
        Streamer.SOURCES.indices.forEach { id ->
            val check = choices.getChildAt(id) as android.widget.CheckBox
            check.isChecked = id in selected
            val offset = mapping[id]
            val target = offset?.let { results.firstOrNull { r -> r.port == base + it }?.pc?.sourceName ?: Streamer.pcSourceName(it) }
            check.text = Streamer.shortName(id) + if (offset == null) "" else "  →  $target · ${base + offset}"
        }
        findViewById<Button>(R.id.mute).apply {
            isEnabled = streams.isNotEmpty()
            text = if (prefs.getBoolean("muted", false)) "Unmute phone mic" else "Mute phone mic"
        }
        streams.forEach { s ->
            val offset = s.port - base
            val pcName = results.firstOrNull { it.port == s.port }?.pc?.sourceName ?: Streamer.pcSourceName(offset)
            val result = results.firstOrNull { it.port == s.port }
            when {
                s.error != null -> line("✕ ${s.name}  → :${s.port}  → $pcName — ${s.error}", getColor(R.color.danger))
                result == null -> line("… ${s.name}  → :${s.port}  → $pcName · peak ${s.peakLevel.get() * 100 / 32767}%", getColor(R.color.text))
                SystemClock.elapsedRealtime() - checkedAt > HEALTH_FRESH_MS -> line("${s.name} · PC check expired", getColor(R.color.warn))
                result.receiving -> line("● ${s.name}  → :${s.port}  → $pcName · peak ${s.peakLevel.get() * 100 / 32767}% · ${result.detail.lineSequence().first()}",
                    getColor(if (result.output == PcOutput.FLOWING) R.color.accent else R.color.warn))
                else -> {
                    // Full text lives in Health details; one short phrase here.
                    val why = if (!result.reachable) "PC port not listening/unreachable" else result.detail.lineSequence().first()
                    line("○ ${s.name}  → :${s.port}  → $pcName · peak ${s.peakLevel.get() * 100 / 32767}% · $why", getColor(R.color.warn))
                }
            }
        }
    }

    private fun renderVisualizer() {
        val streams = StreamService.streamers
        vizToggle.text = if (visual) getString(R.string.viz_on) else getString(R.string.viz_off)
        vizScale.text = getString(R.string.viz_scale, spectrogram.seconds)
        vizSource.isEnabled = streams.size > 1
        vizSource.text = if (streams.isEmpty()) getString(R.string.viz_none) else getString(R.string.viz_pick_source, currentVisualized(streams)?.name ?: streams[0].name)
        // Only draw while the Audio screen is actually showing.
        val watching = if (visual && visible && screen == Screen.AUDIO) currentVisualized(streams) else null
        spectrogram.watch(watching)
        spectrogram.idleText = when {
            streams.isEmpty() -> "start streaming to see the spectrogram"
            !visual -> "visualizer off"
            else -> ""
        }
    }

    private fun currentVisualized(streams: List<Streamer>): Streamer? {
        if (streams.isEmpty()) return null
        var chosen = streams.firstOrNull { it.port == visualizedPort }
        if (chosen == null) { chosen = streams[0]; visualizedPort = chosen.port }
        return chosen
    }

    private fun cycleVisualized() {
        val streams = StreamService.streamers
        if (streams.isEmpty()) return
        val at = streams.indexOfFirst { it.port == visualizedPort }
        visualizedPort = streams[(at + 1).mod(streams.size)].port
        render()
    }

    private fun dp(n: Int) = (n * resources.displayMetrics.density).toInt()

    private companion object {
        const val AUX_SLOTS = "key_slots"
        const val ZONE_SLOTS = "zone_slots"
        const val PANE_SLOTS = "pane_slots"
        const val PREFIX_SLOT = "tmux_prefix"
        const val LAYOUT_VERSION = 2
        const val REQUEST_PAIR = 101
        const val STATE_SCREEN = "screen"
        const val STATE_EDITING = "editing"
        const val STATE_AUX = "aux"
        const val STATE_KEYBOARD = "keyboard"
        const val KEY_LEFT = 51
        const val KEY_RIGHT = 52
        const val KEY_UP = 53
        const val KEY_DOWN = 54
        const val WHEEL_CAP = 48
        const val REPEAT_DELAY_MS = 400L
        const val REPEAT_MS = 60L
        val HEX32 = Regex("[0-9a-fA-F]{32}")
        val AUX_IDS = intArrayOf(
            R.id.aux_slot_0, R.id.aux_slot_1, R.id.aux_slot_2, R.id.aux_slot_3,
            R.id.aux_slot_4, R.id.aux_slot_5, R.id.aux_slot_6, R.id.aux_slot_7,
            R.id.aux_slot_8, R.id.aux_slot_9, R.id.aux_slot_10, R.id.aux_slot_11,
            R.id.aux_slot_12, R.id.aux_slot_13, R.id.aux_slot_14, R.id.aux_slot_15,
        )
    }
}
