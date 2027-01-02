package dev.shayna.voiceportal

import android.content.Context
import android.content.SharedPreferences
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.os.Bundle
import android.os.Parcelable
import android.util.AttributeSet
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.widget.Button
import android.widget.FrameLayout
import android.widget.LinearLayout
import kotlin.math.abs
import kotlin.math.min

/**
 * Place above ThumbPad in the same, equally-sized FrameLayout. Normal touches fall through;
 * editor touches are local and never invoke a desktop binding. The parent suspends ThumbPad
 * from onEditingChanged before this layer starts editing.
 */
class PadButtonLayer @JvmOverloads constructor(context: Context, attrs: AttributeSet? = null) :
    FrameLayout(context, attrs) {
    var onLayoutChanged: (() -> Unit)? = null
    var onEditingChanged: ((Boolean) -> Unit)? = null
    var onBindingEdit: ((Slot, (Slot) -> Unit) -> Unit)? = null
        set(value) { field = value; updateTools() }

    var currentButtons: List<PadButton> = emptyList()
        private set
    var isEditing: Boolean = false
        private set

    private var preferences: SharedPreferences? = null
    private var defaultButtons: List<PadButton> = emptyList()
    private var entrySnapshot: List<PadButton> = emptyList()
    private val undoHistory = ArrayList<List<PadButton>>()
    private val redoHistory = ArrayList<List<PadButton>>()
    private lateinit var redoTool: Button
    private var exitOnLift = false
    private var selectedId = -1L
    private var pressedZone = -1
    private var editSession = 0L
    private var cachedBounds = emptyArray<RectF>()
    private val density = resources.displayMetrics.density
    private val slop = ViewConfiguration.get(context).scaledTouchSlop.toFloat()
    private val fill = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.rgb(0x12, 0x18, 0x14) }
    private val stroke = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.rgb(0x8C, 0xCF, 0xA3); style = Paint.Style.STROKE; strokeWidth = 1.5f * density
    }
    private val text = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.rgb(0xE6, 0xE6, 0xE6)
        textSize = 14f * resources.displayMetrics.scaledDensity
        textAlign = Paint.Align.CENTER
        typeface = android.graphics.Typeface.create("sans-serif-medium", android.graphics.Typeface.NORMAL)
    }
    private val handle = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.rgb(0x91, 0xBC, 0xE8) }
    private val path = Path()
    private val tools = LinearLayout(context).apply {
        orientation = LinearLayout.VERTICAL
        setBackgroundColor(Color.rgb(0x12, 0x18, 0x14))
        visibility = View.GONE
    }
    private lateinit var bindTool: Button
    private lateinit var deleteTool: Button
    private lateinit var undoTool: Button
    private var dragId = -1L
    private var pointerId = -1
    private var dragStartX = 0f
    private var dragStartY = 0f
    private var dragButton: PadButton? = null
    private var dragSnapshot: List<PadButton>? = null
    private var resizing = false
    private var moved = false
    private var nextButtonId = 1L
    private var placementX = .5f
    private var placementY = .5f
    private val showTools = Runnable {
        if (isEditing && pointerId >= 0) {
            finishDrag(cancel = false)
            tools.visibility = View.VISIBLE
            if (selectedId < 0) addButton() else editSelectedBinding()
        }
    }
    private val labelTypeface = android.graphics.Typeface.create("sans-serif-medium", android.graphics.Typeface.NORMAL)

    init {
        setWillNotDraw(false)
        isNestedScrollingEnabled = false
        importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_YES
        setOnLongClickListener {
            if (isEditing) {
                tools.visibility = View.VISIBLE
                updateDescription()
                true
            } else false
        }
        val firstRow = LinearLayout(context)
        val secondRow = LinearLayout(context)
        fun tool(row: LinearLayout, label: String, action: () -> Unit): Button {
            val button = Button(context).apply {
                text = label
                isAllCaps = false
                textSize = 12f
                minWidth = 0
                minimumWidth = 0
                setPadding(0, 0, 0, 0)
                contentDescription = "$label pad button layout"
                setOnClickListener { action() }
            }
            row.addView(button, LinearLayout.LayoutParams(0, (48 * density).toInt(), 1f))
            return button
        }
        tool(firstRow, "Add") { addButton() }
        bindTool = tool(firstRow, "Bind") { editSelectedBinding() }
        deleteTool = tool(firstRow, "Delete") { deleteSelected() }
        tool(firstRow, "Hide tools") {
            tools.visibility = View.GONE
            updateDescription()
            announceForAccessibility("Tools hidden. Hold anywhere on the pad to show them again.")
        }
        undoTool = tool(secondRow, "Undo") { undo() }
        redoTool = tool(secondRow, "Redo") {
            if (redoHistory.isNotEmpty()) {
                undoHistory.add(currentButtons)
                currentButtons = redoHistory.removeAt(redoHistory.lastIndex)
                changed()
            }
        }
        tool(secondRow, "To back") {
            val button = currentButtons.firstOrNull { it.id == selectedId } ?: return@tool
            rememberUndo()
            currentButtons = listOf(button) + (currentButtons - button)
            changed()
        }
        tool(secondRow, "Cancel") { cancelEditing() }
        tools.addView(firstRow)
        tools.addView(secondRow)
        addView(tools, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT, Gravity.TOP))
        updateDescription()
    }

    /** Call once after loading/migrating the existing user-owned five zone slots. */
    fun configure(preferences: SharedPreferences, defaultSlots: List<Slot>) {
        this.preferences = preferences
        defaultButtons = PadButtonLayout.defaults(defaultSlots)
        currentButtons = PadButtonLayout.load(preferences, defaultButtons)
        entrySnapshot = currentButtons
        nextButtonId = (currentButtons.maxOfOrNull { it.id } ?: 0L) + 1L
        rebuildBounds()
        updateDescription()
        onLayoutChanged?.invoke()
    }

    fun zoneBounds(width: Int, height: Int): Array<RectF> =
        Array(currentButtons.size) { currentButtons[it].bounds(width, height) }

    /** For the parent's ThumbPad.Listener.onZonePress; affects drawing only. */
    fun setZonePressed(zone: Int, pressed: Boolean) {
        pressedZone = if (pressed) zone else if (pressedZone == zone) -1 else pressedZone
        invalidate()
    }

    fun setEditing(editing: Boolean) {
        if (isEditing == editing) return
        finishDrag(cancel = true)
        if (editing) {
            entrySnapshot = currentButtons
            undoHistory.clear()
            redoHistory.clear()
            editSession++
            // Cancel delayed pad clicks and release any held button before exposing tools.
            onEditingChanged?.invoke(true)
            isEditing = true
        } else {
            preferences?.let { PadButtonLayout.save(it, currentButtons) }
            isEditing = false
            editSession++
            selectedId = -1L
            undoHistory.clear()
            redoHistory.clear()
        }
        pressedZone = -1
        tools.visibility = if (editing) View.VISIBLE else View.GONE
        updateTools()
        updateDescription()
        invalidate()
        if (!editing) onEditingChanged?.invoke(false)
    }

    /** Discard the entire edit session, including binding changes. */
    fun cancelEditing() {
        if (!isEditing) return
        finishDrag(cancel = true)
        currentButtons = entrySnapshot
        changed()
        setEditing(false)
    }

    fun addButton() {
        if (!isEditing) setEditing(true)
        finishDrag(cancel = true)
        rememberUndo()
        val id = nextButtonId++
        val button = PadButton(id, snap(placementX - .12f).coerceIn(0f, .76f),
            snap(placementY - .08f).coerceIn(0f, .84f), .24f, .16f, Slot("Button"))
        currentButtons = currentButtons + button
        selectedId = id
        changed()
        announceForAccessibility("Button added. Drag to move, drag its lower right handle to resize, or choose Bind.")
    }

    fun resetDefaults() {
        if (!isEditing) setEditing(true)
        finishDrag(cancel = true)
        rememberUndo()
        currentButtons = defaultButtons
        selectedId = -1L
        changed()
    }

    fun deleteSelected() {
        if (!isEditing || currentButtons.none { it.id == selectedId }) return
        finishDrag(cancel = true)
        rememberUndo()
        currentButtons = currentButtons.filterNot { it.id == selectedId }
        selectedId = -1L
        changed()
    }

    fun editSelectedBinding() {
        if (!isEditing) return
        val edit = onBindingEdit ?: return
        val button = currentButtons.firstOrNull { it.id == selectedId } ?: return
        val session = editSession
        edit(button.slot) { replacement ->
            // A dialog completing after Cancel/Done must not modify another session.
            if (isEditing && session == editSession && currentButtons.any { it.id == button.id }) {
                rememberUndo()
                currentButtons = currentButtons.map { if (it.id == button.id) it.copy(slot = replacement) else it }
                changed()
            }
        }
    }

    fun undo() {
        if (!isEditing) return
        finishDrag(cancel = true)
        if (undoHistory.isEmpty()) return
        redoHistory.add(currentButtons)
        currentButtons = undoHistory.removeAt(undoHistory.lastIndex)
        if (currentButtons.none { it.id == selectedId }) selectedId = -1L
        changed()
    }

    private fun rememberUndo() {
        redoHistory.clear()
        undoHistory.add(currentButtons)
    }

    fun selectZone(index: Int) {
        selectedId = currentButtons.getOrNull(index)?.id ?: -1L
        updateTools()
        updateDescription()
        invalidate()
    }

    private fun snap(value: Float) = kotlin.math.round(value * 16f) / 16f

    private fun changed() {
        rebuildBounds()
        updateTools()
        updateDescription()
        invalidate()
        onLayoutChanged?.invoke()
    }

    private fun updateTools() {
        if (!::bindTool.isInitialized) return
        val selected = currentButtons.any { it.id == selectedId }
        bindTool.isEnabled = selected && onBindingEdit != null
        deleteTool.isEnabled = selected
        redoTool.isEnabled = redoHistory.isNotEmpty()
        undoTool.isEnabled = undoHistory.isNotEmpty()
    }

    private fun updateDescription() {
        val labels = currentButtons.joinToString(", ") { it.slot.label.ifEmpty { "Unbound" } }
        val selected = currentButtons.firstOrNull { it.id == selectedId }
        contentDescription = if (isEditing) {
            "Pad layout editor. ${selected?.let { "Selected ${it.slot.label}. " }.orEmpty()}" +
                "Drag a button to move it. Drag the lower right handle to resize. " +
                "Hide tools to reach covered buttons; hold anywhere to show tools again. Buttons: $labels"
        } else "Trackpad buttons: $labels"
    }

    private fun rebuildBounds() { cachedBounds = zoneBounds(width, height) }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        // Keep the stored geometry unchanged when the keyboard or rotation resizes the pad.
        finishDrag(cancel = true)
        rebuildBounds()
        onLayoutChanged?.invoke()
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        for (i in currentButtons.indices) {
            val button = currentButtons[i]
            val bounds = cachedBounds[i]
            val selected = isEditing && button.id == selectedId
            val notch = min(7f * density, min(bounds.width(), bounds.height()) / 4)
            path.rewind()
            path.moveTo(bounds.left + notch, bounds.top)
            path.lineTo(bounds.right - notch, bounds.top)
            path.lineTo(bounds.right, bounds.top + notch)
            path.lineTo(bounds.right, bounds.bottom - notch)
            path.lineTo(bounds.right - notch, bounds.bottom)
            path.lineTo(bounds.left + notch, bounds.bottom)
            path.lineTo(bounds.left, bounds.bottom - notch)
            path.lineTo(bounds.left, bounds.top + notch)
            path.close()
            fill.color = if (i == pressedZone) Color.rgb(0x29, 0x43, 0x32) else Color.rgb(0x12, 0x18, 0x14)
            stroke.color = if (selected) handle.color else Color.rgb(0x8C, 0xCF, 0xA3)
            stroke.strokeWidth = (if (selected) 2.5f else 1.5f) * density
            canvas.drawPath(path, fill)
            canvas.drawPath(path, stroke)
            val save = canvas.save()
            canvas.clipRect(bounds.left + 4 * density, bounds.top, bounds.right - 4 * density, bounds.bottom)
            val label = button.slot.label.ifEmpty { "—" }
            text.typeface = labelTypeface
            val available = (bounds.width() - 8 * density).coerceAtLeast(0f)
            val measured = text.measureText(label)
            val scale = if (measured > available && measured > 0) available / measured else 1f
            canvas.scale(scale, 1f, bounds.centerX(), bounds.centerY())
            canvas.drawText(label, bounds.centerX(), bounds.centerY() - (text.ascent() + text.descent()) / 2, text)
            canvas.restoreToCount(save)
            if (selected) {
                canvas.drawCircle(bounds.right - notch, bounds.bottom - notch, 9 * density, handle)
                canvas.drawLine(bounds.right - notch - 4 * density, bounds.bottom - notch + 3 * density,
                    bounds.right - notch + 3 * density, bounds.bottom - notch - 4 * density, fill)
            }
        }
    }

    override fun dispatchTouchEvent(event: MotionEvent): Boolean {
        if (!isEditing) return false
        if (event.actionMasked == MotionEvent.ACTION_DOWN) {
            parent?.requestDisallowInterceptTouchEvent(true)
            stopNestedScroll()
        }
        return super.dispatchTouchEvent(event)
    }

    override fun onInterceptTouchEvent(event: MotionEvent): Boolean = false

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (!isEditing) return false
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                parent?.requestDisallowInterceptTouchEvent(true)
                stopNestedScroll()
                finishDrag(cancel = true)
                val selectedIndex = currentButtons.indexOfFirst { it.id == selectedId }
                val selectedBounds = cachedBounds.getOrNull(selectedIndex)
                val handleRadius = 24 * density
                resizing = selectedBounds != null &&
                    abs(event.x - selectedBounds.right) <= handleRadius && abs(event.y - selectedBounds.bottom) <= handleRadius
                val index = if (resizing) selectedIndex else cachedBounds.indexOfLast { it.contains(event.x, event.y) }
                exitOnLift = index < 0 && selectedId < 0
                selectedId = currentButtons.getOrNull(index)?.id ?: -1L
                if (index < 0 && width > 0 && height > 0) {
                    placementX = (event.x / width).coerceIn(0f, 1f)
                    placementY = (event.y / height).coerceIn(0f, 1f)
                }
                dragId = selectedId
                dragButton = currentButtons.getOrNull(index)
                dragSnapshot = currentButtons
                pointerId = event.getPointerId(0)
                dragStartX = event.x
                dragStartY = event.y
                moved = false
                updateTools()
                updateDescription()
                invalidate()
                postDelayed(showTools, ViewConfiguration.getLongPressTimeout().toLong())
            }
            MotionEvent.ACTION_MOVE -> {
                val index = event.findPointerIndex(pointerId)
                if (index < 0 || width <= 0 || height <= 0) return true
                val dxPixels = event.getX(index) - dragStartX
                val dyPixels = event.getY(index) - dragStartY
                if (!moved && abs(dxPixels) <= slop && abs(dyPixels) <= slop) return true
                removeCallbacks(showTools)
                moved = true
                val button = dragButton ?: return true
                val dx = dxPixels / width
                val dy = dyPixels / height
                val replacement = if (resizing) {
                    val minWidth = min(44 * density / width, 1f - button.x)
                    val minHeight = min(44 * density / height, 1f - button.y)
                    button.copy(width = snap(button.width + dx).coerceIn(minWidth, 1f - button.x),
                        height = snap(button.height + dy).coerceIn(minHeight, 1f - button.y))
                } else button.copy(x = snap(button.x + dx).coerceIn(0f, 1f - button.width),
                    y = snap(button.y + dy).coerceIn(0f, 1f - button.height))
                currentButtons = currentButtons.map { if (it.id == dragId) replacement else it }
                changed()
            }
            MotionEvent.ACTION_POINTER_DOWN -> finishDrag(cancel = true)
            MotionEvent.ACTION_POINTER_UP -> if (event.getPointerId(event.actionIndex) == pointerId) finishDrag(cancel = true)
            MotionEvent.ACTION_UP -> {
                val tap = pointerId >= 0 && !moved
                val button = dragButton
                finishDrag(cancel = false)
                if (tap && exitOnLift) setEditing(false)
                else if (tap && button != null && currentButtons.lastOrNull() != button) {
                    rememberUndo()
                    currentButtons = (currentButtons - button) + button
                    changed()
                }
                performClick()
            }
            MotionEvent.ACTION_CANCEL -> finishDrag(cancel = true)
        }
        return true
    }

    private fun finishDrag(cancel: Boolean) {
        removeCallbacks(showTools)
        val before = dragSnapshot
        dragButton = null
        dragSnapshot = null
        dragId = -1L
        pointerId = -1
        if (before != null && currentButtons != before) {
            if (cancel) currentButtons = before else { redoHistory.clear(); undoHistory.add(before) }
            changed()
        }
        moved = false
    }

    override fun performClick(): Boolean { super.performClick(); return true }

    override fun onSaveInstanceState(): Parcelable = Bundle().apply {
        putParcelable("parent", super.onSaveInstanceState())
        putString("buttons", PadButtonLayout.encode(currentButtons))
        putString("snapshot", PadButtonLayout.encode(entrySnapshot))
        putStringArrayList("undo", ArrayList(undoHistory.map { PadButtonLayout.encode(it) }))
        putBoolean("editing", isEditing)
        putBoolean("tools_visible", tools.visibility == View.VISIBLE)
        putLong("selected", selectedId)
        putLong("next_id", nextButtonId)
    }

    override fun onRestoreInstanceState(state: Parcelable?) {
        if (state !is Bundle) { super.onRestoreInstanceState(state); return }
        @Suppress("DEPRECATION")
        super.onRestoreInstanceState(state.getParcelable("parent"))
        try {
            currentButtons = PadButtonLayout.decode(requireNotNull(state.getString("buttons")))
            nextButtonId = maxOf(state.getLong("next_id", 1L), (currentButtons.maxOfOrNull { it.id } ?: 0L) + 1L)
            entrySnapshot = PadButtonLayout.decode(requireNotNull(state.getString("snapshot")))
            undoHistory.clear()
            redoHistory.clear()
            state.getStringArrayList("undo")?.forEach { undoHistory.add(PadButtonLayout.decode(it)) }
            isEditing = state.getBoolean("editing")
            selectedId = state.getLong("selected", -1L)
            editSession++
            tools.visibility = if (isEditing && state.getBoolean("tools_visible", true)) View.VISIBLE else View.GONE
        } catch (_: Exception) {
            // Keep the configured persisted layout if Android's transient state is invalid.
            currentButtons = preferences?.let { PadButtonLayout.load(it, defaultButtons) } ?: defaultButtons
            nextButtonId = (currentButtons.maxOfOrNull { it.id } ?: 0L) + 1L
            entrySnapshot = currentButtons
            undoHistory.clear()
            redoHistory.clear()
            selectedId = -1L
            isEditing = false
            tools.visibility = View.GONE
        }
        changed()
        onEditingChanged?.invoke(isEditing)
    }

    override fun onDetachedFromWindow() {
        finishDrag(cancel = true)
        super.onDetachedFromWindow()
    }
}
