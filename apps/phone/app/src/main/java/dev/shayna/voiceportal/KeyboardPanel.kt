package dev.shayna.voiceportal

import android.app.AlertDialog
import android.content.Context
import android.content.SharedPreferences
import android.graphics.Color
import android.text.InputType
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.Button
import android.widget.EditText
import android.widget.GridLayout
import android.widget.HorizontalScrollView
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import org.json.JSONArray
import org.json.JSONObject

/** Dock beneath the weighted trackpad in an adjustResize activity; the system owns the IME. */
class KeyboardPanel(context: Context, private val preferences: SharedPreferences) : LinearLayout(context) {
    var editing = false
        set(value) { field = value; if (!value) rebuildGrid() }
    var enterEdit: () -> Unit = {}
    var onPanelVisible: (Boolean) -> Unit = {}
    var onTextCommitted: (String) -> Boolean = { false }
    var onKey: (Int, Int) -> Boolean = { _, _ -> false }
    var onBinding: (Slot) -> Unit = { if (it.steps.singleOrNull() == BindingStep.Keyboard) hideKeyboard() }
    var onEditBinding: (Slot, (Slot) -> Unit) -> Unit = { _, _ -> }

    val editor = RemoteKeyboardView(context)
    val rows: Int get() = rowCount
    val columns: Int get() = columnCount

    val isKeyboardVisible: Boolean get() = keyboardVisible
    private var rowCount = 2
    private var columnCount = 6
    private val bindings = ArrayList<Slot>()
    private var page = 0
    private var modifiers = 0
    private var keyboardVisible = false
    private var panelOpen = preferences.getBoolean("panel_open", false)
    private val horizontal: HorizontalScrollView
    private val toolbar: LinearLayout
    private val vertical: ScrollView
    private val grid = GridLayout(context)
    private val pageLabel = TextView(context)
    private val previous = Button(context)
    private val next = Button(context)
    private val modifierButtons = ArrayList<Pair<Button, Int>>()

    init {
        orientation = VERTICAL
        setBackgroundColor(Color.rgb(19, 31, 26))
        load()
        toolbar = LinearLayout(context).apply {
            gravity = Gravity.CENTER_VERTICAL
            orientation = HORIZONTAL
        }

        val configure = toolbarButton("Layout") { showPanelEditor() }
        val keys = toolbarButton("Keys…") { showKeys() }
        previous.text = "‹"
        previous.contentDescription = "Previous shortcut page"
        previous.setOnClickListener { if (page > 0) { page--; rebuildGrid() } }
        next.text = "›"
        next.contentDescription = "Next shortcut page"
        next.setOnClickListener { if (page + 1 < pageCount()) { page++; rebuildGrid() } }
        for (button in listOf(keys, configure, previous, next)) {
            button.setBackgroundResource(R.drawable.border_key)
            button.isFocusable = false
            button.isFocusableInTouchMode = false
            button.minWidth = 0
            button.minimumWidth = 0
            button.setPadding(dp(4), 0, dp(4), 0)
        }

        toolbar.addView(keys, LayoutParams(0, dp(48), 1f))
        toolbar.addView(configure, LayoutParams(0, dp(48), 1f))
        toolbar.addView(previous, LayoutParams(dp(48), dp(48)))
        pageLabel.gravity = Gravity.CENTER
        pageLabel.setTextColor(Color.LTGRAY)
        toolbar.addView(pageLabel, LayoutParams(dp(42), dp(48)))
        toolbar.addView(next, LayoutParams(dp(48), dp(48)))
        addView(toolbar, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT))

        // Eight columns remain finger-sized on narrow phones instead of crushing arrow keys.
        horizontal = HorizontalScrollView(context).apply {
            isFillViewport = true
            isHorizontalScrollBarEnabled = true
            addView(grid, ViewGroup.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT))
        }
        vertical = ScrollView(context).apply {
            isFillViewport = false
            addView(horizontal, ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT))
        }
        // Large operator-selected grids scroll here rather than consuming the entire reduced pad.
        addView(vertical, LayoutParams(LayoutParams.MATCH_PARENT, dp(108)))
        editor.onTextCommitted = { onTextCommitted(it) }
        editor.onKey = { key, mods -> onKey(key, mods) }
        addView(editor, LayoutParams(LayoutParams.MATCH_PARENT, dp(30)))
        rebuildGrid()
        if (android.os.Build.VERSION.SDK_INT >= 30) {
            setOnApplyWindowInsetsListener { _, insets ->
                observeKeyboard(insets.isVisible(android.view.WindowInsets.Type.ime()))
                insets
            }
        } else {
            viewTreeObserver.addOnGlobalLayoutListener {
                val frame = android.graphics.Rect()
                getWindowVisibleDisplayFrame(frame)
                observeKeyboard(rootView.height - frame.bottom > dp(100))
            }
        }
    }

    fun refreshPanel() {
        toolbar.visibility = if (panelOpen) VISIBLE else GONE
        vertical.visibility = toolbar.visibility
        editor.visibility = if (keyboardVisible) VISIBLE else GONE
        visibility = if (panelOpen || keyboardVisible) VISIBLE else GONE
        onPanelVisible(visibility == VISIBLE)
    }

    fun openPanel() { if (!panelOpen) togglePanel() }

    fun togglePanel() {
        panelOpen = !panelOpen
        preferences.edit().putBoolean("panel_open", panelOpen).apply()
        refreshPanel()
    }

    fun showKeyboard() {
        keyboardVisible = true
        refreshPanel()
        editor.showKeyboard()
    }

    fun hideKeyboard() {
        editor.hideKeyboard()
        keyboardVisible = false
        refreshPanel()
    }

    fun toggleKeyboard() {
        if (keyboardVisible) hideKeyboard() else showKeyboard()
    }

    private fun observeKeyboard(shown: Boolean) {
        if (shown != keyboardVisible && editor.hasFocus()) {
            keyboardVisible = shown
            refreshPanel()
        }
    }

    /** Parent owns sticky modifiers; call after every modifier change and shortcut delivery. */
    fun setModifiers(value: Int) {
        modifiers = value
        for ((button, mask) in modifierButtons) button.isActivated = value and mask != 0
        updateModifierColors()
    }

    /** Public menu entry for the activity as well as the always-visible Panel button. */
    fun showPanelEditor() {
        val sheet = AlertDialog.Builder(context)
            .setTitle("Shortcut panel")
            .setItems(arrayOf("Rows and columns", "Add shortcut", "Remove shortcut", "Edit shortcut"), null)
            .setNegativeButton("Back", null).show()
        sheet.listView.setOnItemClickListener { _, _, which, _ ->
                when (which) {
                    0 -> showDimensions()
                    1 -> editNewBinding()
                    2 -> chooseBinding(false)
                    3 -> chooseBinding(true)
                }
        }
    }

    private fun showKeys() {
        editor.finishComposition()
        showKeyPicker(context) { key -> onBinding(Slot(key.label, listOf(BindingStep.Key(key.id)))) }
    }

    private var downX = 0f
    private var downY = 0f
    private var paging = false

    override fun dispatchTouchEvent(event: android.view.MotionEvent): Boolean {
        when (event.actionMasked) {
            android.view.MotionEvent.ACTION_DOWN -> {
                downX = event.x
                downY = event.y
                paging = false
            }
            android.view.MotionEvent.ACTION_MOVE -> {
                val dx = event.x - downX
                if (!paging && kotlin.math.abs(dx) > dp(24) && kotlin.math.abs(dx) > 2 * kotlin.math.abs(event.y - downY)
                    && !horizontal.canScrollHorizontally(if (dx < 0) 1 else -1)) {
                    paging = true
                    val cancel = android.view.MotionEvent.obtain(event)
                    cancel.action = android.view.MotionEvent.ACTION_CANCEL
                    super.dispatchTouchEvent(cancel)
                    cancel.recycle()
                }
            }
            android.view.MotionEvent.ACTION_UP -> if (paging && kotlin.math.abs(event.x - downX) > dp(48)) {
                page += if (event.x < downX) 1 else -1
                rebuildGrid()
                horizontal.scrollTo(0, 0)
            }
        }
        return paging || super.dispatchTouchEvent(event)
    }

    private fun toolbarButton(label: String, action: () -> Unit) = Button(context).apply {
        text = label
        isAllCaps = false
        setOnClickListener { action() }
    }

    private fun pageCount(): Int =
        ((bindings.size.toLong() + capacity() - 1) / capacity()).toInt().coerceAtLeast(1)
    private fun capacity(): Long = rowCount.toLong() * columnCount

    private fun rebuildGrid() {
        page = page.coerceIn(0, pageCount() - 1)
        grid.removeAllViews()
        modifierButtons.clear()
        val offset = (page * capacity()).toInt()
        // Only occupied cells and the next add target exist as Views. Configured dimensions
        // can be arbitrarily large without allocating a grid full of empty buttons or axes.
        val cellCount = minOf(capacity(), bindings.size.toLong() - offset + 1).toInt()
        val renderedColumns = minOf(columnCount, cellCount)
        grid.rowCount = ((cellCount.toLong() + columnCount - 1) / columnCount).toInt()
        grid.columnCount = renderedColumns
        for (cell in 0 until cellCount) {
            val index = offset + cell
            val slot = bindings.getOrNull(index)
            val button = Button(context).apply {
                setBackgroundResource(R.drawable.border_key)
                text = slot?.label ?: "+"
                isAllCaps = false
                isFocusable = false
                isFocusableInTouchMode = false
                minWidth = dp(48)
                minimumWidth = dp(48)
                minHeight = dp(48)
                minimumHeight = dp(48)
                maxLines = 2
                textSize = 12f
                setPadding(dp(2), 0, dp(2), 0)
                contentDescription = if (slot == null) "Add shortcut" else "${slot.label}. Hold to edit."
                setOnClickListener {
                    if (slot == null) editNewBinding(index) else if (editing) editBinding(index, slot) else onBinding(slot)
                }
                setOnLongClickListener {
                    if (!editing) { enterEdit(); isSelected = true } else if (slot == null) editNewBinding(index) else editBinding(index, slot)
                    true
                }
            }
            val sticky = slot?.steps?.singleOrNull() as? BindingStep.Modifier
            if (sticky != null) modifierButtons += button to sticky.mask
            val params = GridLayout.LayoutParams(
                GridLayout.spec(cell / columnCount), GridLayout.spec(cell % columnCount, 1f)
            ).apply {
                width = 0
                height = dp(48)
                setMargins(dp(3), dp(3), dp(3), dp(3))
            }
            grid.addView(button, params)
        }
        grid.minimumWidth = (renderedColumns.toLong() * dp(54)).coerceAtMost(Int.MAX_VALUE.toLong()).toInt()
        pageLabel.text = "${page + 1}/${pageCount()}"
        previous.isEnabled = page > 0
        next.isEnabled = page + 1 < pageCount()
        setModifiers(modifiers)
    }

    private fun updateModifierColors() {
        for ((button, mask) in modifierButtons) {
            button.setTextColor(if (modifiers and mask != 0) Color.rgb(0x8C, 0xCF, 0xA3) else Color.LTGRAY)
            button.contentDescription = "${button.text}, ${if (modifiers and mask != 0) "armed" else "off"}. Hold to edit."
        }
    }

    private fun editBinding(index: Int, old: Slot) {
        onEditBinding(old) { replacement ->
            // Editors may be asynchronous; don't overwrite a different slot after a removal.
            if (bindings.getOrNull(index) == old) {
                bindings[index] = replacement
                save()
                rebuildGrid()
            }
        }
    }

    private fun editNewBinding(index: Int = bindings.size) {
        onEditBinding(Slot("Space", listOf(BindingStep.Key(60)))) { slot ->
            bindings.add(index.coerceAtMost(bindings.size), slot)
            page = (index.coerceAtMost(bindings.lastIndex).toLong() / capacity()).toInt()
            save()
            rebuildGrid()
        }
    }

    private fun chooseBinding(edit: Boolean) {
        if (bindings.isEmpty()) {
            Toast.makeText(context, "No shortcuts. Choose Add shortcut.", Toast.LENGTH_SHORT).show()
            return
        }
        AlertDialog.Builder(context)
            .setTitle(if (edit) "Edit shortcut" else "Remove shortcut")
            .setItems(bindings.mapIndexed { index, slot -> "${index + 1}. ${slot.label}" }.toTypedArray()) { _, index ->
                if (edit) editBinding(index, bindings[index])
                else {
                    bindings.removeAt(index)
                    save()
                    rebuildGrid()
                }
            }
            .setNegativeButton("Back", null)
            .show()
    }

    private fun showDimensions() {
        val fields = LinearLayout(context).apply {
            orientation = VERTICAL
            setPadding(dp(20), dp(8), dp(20), 0)
        }
        fun dimension(label: String, value: Int): EditText {
            fields.addView(TextView(context).apply { text = label })
            return EditText(context).apply {
                inputType = InputType.TYPE_CLASS_NUMBER
                setText(value.toString())
                selectAll()
                fields.addView(this)
            }
        }
        val rowInput = dimension("Rows", rowCount)
        val columnInput = dimension("Columns", columnCount)
        val dialog = AlertDialog.Builder(context)
            .setTitle("Shortcut grid size")
            .setMessage("Choose how many shortcuts fit on each page. Swipe to reach the rest.")
            .setView(fields)
            .setPositiveButton("Save", null)
            .setNegativeButton("Back", null)
            .create()
        dialog.setOnShowListener {
            dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener {
                val r = rowInput.text.toString().toIntOrNull()
                val c = columnInput.text.toString().toIntOrNull()
                if (r == null || r <= 0) {
                    rowInput.error = "Enter a positive number"
                } else if (c == null || c <= 0) {
                    columnInput.error = "Enter a positive number"
                } else {
                    rowCount = r
                    columnCount = c
                    page = 0
                    save()
                    rebuildGrid()
                    dialog.dismiss()
                }
            }
        }
        dialog.show()
    }

    private fun load() {
        val value = preferences.getString(PREF_KEY, null)
        if (value == null) {
            bindings.addAll(defaultBindings())
            return
        }
        try {
            val json = JSONObject(value)
            val r = json.getInt("rows")
            val c = json.getInt("columns")
            require(r > 0 && c > 0)
            val slots = json.getJSONArray("slots")
            val decoded = ArrayList<Slot>(slots.length())
            for (index in 0 until slots.length()) decoded += SlotCodec.decode(slots.getJSONObject(index))
            rowCount = r
            columnCount = c
            bindings.addAll(decoded)
        } catch (_: org.json.JSONException) {
            bindings.addAll(defaultBindings())
        } catch (_: IllegalArgumentException) {
            bindings.addAll(defaultBindings())
        }
    }

    private fun save() {
        val slots = JSONArray()
        for (slot in bindings) slots.put(SlotCodec.encode(slot))
        preferences.edit().putString(PREF_KEY, JSONObject()
            .put("rows", rowCount).put("columns", columnCount).put("slots", slots).toString()).apply()
    }

    private fun dp(value: Int): Int = (value * resources.displayMetrics.density + 0.5f).toInt()

    companion object {
        private const val PREF_KEY = "keyboard_panel_v1"

        private fun defaultBindings(): List<Slot> {
            fun key(label: String, id: Int) = Slot(label, listOf(BindingStep.Key(id)))
            fun modifier(label: String, mask: Int) = Slot(label, listOf(BindingStep.Modifier(mask)))
            return listOf(
                key("/", 69), key("|", 70), key("−", 67), key("Home", 49),
                key("↑", 53), key("End", 50), key("Menu", 64), modifier("Shift", 4),
                modifier("Ctrl", 1), modifier("Alt", 2), modifier("Super", 8), key("←", 51),
                key("↓", 54), key("→", 52), key("Space", 60), key("Enter", 62),
            )
        }
    }
}
