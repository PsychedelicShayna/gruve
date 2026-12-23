package dev.shayna.voiceportal

import android.app.AlertDialog
import android.content.Context
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.text.InputType
import android.view.Gravity
import android.view.View
import android.widget.*

/** A bounded sequence workspace. Numbers denote execution order, never key identities. */
object BindingEditor {
    private const val BASE = 0xff243449.toInt()
    private const val PANEL = 0xff34495f.toInt()
    private const val BORDER = 0xff68829a.toInt()
    private const val INK = 0xffedf4fa.toInt()
    private const val ACCENT = 0xff80d2e4.toInt()

    private class Surface(val context: Context) {
        fun dp(n: Int) = (n * context.resources.displayMetrics.density).toInt()
        fun column() = LinearLayout(context).apply { orientation = LinearLayout.VERTICAL }
        fun row() = LinearLayout(context).apply { orientation = LinearLayout.HORIZONTAL; gravity = Gravity.CENTER_VERTICAL }
        fun background(color: Int = PANEL) = GradientDrawable().apply {
            setColor(color); cornerRadius = dp(7).toFloat(); setStroke(dp(1), BORDER)
        }
        fun text(value: String) = TextView(context).apply {
            text = value; textSize = 14f; setTextColor(INK)
            typeface = Typeface.create("sans-serif", Typeface.NORMAL)
            setPadding(dp(4), dp(6), dp(4), dp(6))
        }
        fun field(hintText: String, value: String = "") = EditText(context).apply {
            hint = hintText; setText(value); setTextColor(INK); setHintTextColor(ACCENT)
            textSize = 15f; setSingleLine(); minHeight = dp(48)
        }
        fun button(value: String) = Button(context).apply {
            text = value; isAllCaps = false; textSize = 14f; setTextColor(INK)
            typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
            minHeight = dp(48); minimumWidth = dp(48); background = background()
            setPadding(dp(10), dp(4), dp(10), dp(4))
        }
        fun picker(values: List<String>) = Spinner(context).apply {
            adapter = object : ArrayAdapter<String>(context, android.R.layout.simple_spinner_dropdown_item, values) {
                override fun getView(position: Int, convertView: View?, parent: android.view.ViewGroup): View =
                    super.getView(position, convertView, parent).apply {
                        (this as TextView).setTextColor(INK); setBackgroundColor(PANEL)
                    }
                override fun getDropDownView(position: Int, convertView: View?, parent: android.view.ViewGroup): View =
                    super.getDropDownView(position, convertView, parent).apply {
                        (this as TextView).setTextColor(INK); setBackgroundColor(PANEL); minimumHeight = dp(48)
                    }
            }
            minimumHeight = dp(48)
        }
        fun dialog(title: String, body: View): AlertDialog = AlertDialog.Builder(context)
            .setTitle(title).setView(body).setPositiveButton("Save", null).setNegativeButton("Cancel", null).create()
        fun show(dialog: AlertDialog) {
            dialog.show()
            val metrics = context.resources.displayMetrics
            dialog.window?.setBackgroundDrawable(background(BASE))
            dialog.window?.setLayout((metrics.widthPixels * .94f).toInt(), android.view.WindowManager.LayoutParams.WRAP_CONTENT)
            dialog.getButton(AlertDialog.BUTTON_POSITIVE)?.apply { isAllCaps = false; setTextColor(ACCENT) }
            dialog.getButton(AlertDialog.BUTTON_NEGATIVE)?.apply { isAllCaps = false; setTextColor(INK) }
        }
        fun bounded(body: View): ScrollView = object : ScrollView(context) {
            override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
                val maximum = (resources.displayMetrics.heightPixels * .66f).toInt()
                val limit = if (View.MeasureSpec.getMode(heightMeasureSpec) == View.MeasureSpec.UNSPECIFIED)
                    maximum else minOf(maximum, View.MeasureSpec.getSize(heightMeasureSpec))
                super.onMeasure(widthMeasureSpec, View.MeasureSpec.makeMeasureSpec(limit, View.MeasureSpec.AT_MOST))
            }
        }.apply { isFillViewport = false; addView(body) }
    }

    fun show(context: Context, initial: Slot, library: BindingLibrary, title: String,
             keyOnly: Boolean = false, reset: Slot? = null, save: (Slot) -> Unit) {
        val s = Surface(context)
        val body = s.column().apply { setPadding(s.dp(12), s.dp(8), s.dp(12), s.dp(8)) }
        val error = s.text("").apply { setTextColor(0xffffc2b8.toInt()) }
        val reference = (initial.steps.singleOrNull() as? BindingStep.Preset)?.name
        val entry = try { reference?.let(library::find) } catch (e: Exception) { error.text = e.message; null }
        var editingName = entry?.takeUnless { it.builtIn }?.name
        val steps = (if (editingName != null) entry!!.steps else initial.steps).map { it as BindingStep? }.toMutableList()
        if (steps.isEmpty()) steps.add(null)
        if (keyOnly) {
            val key = steps.filterIsInstance<BindingStep.Key>().firstOrNull()
            steps.clear(); steps.add(key)
        }
        val label = s.field("Button label", initial.label)
        body.addView(label)
        val presetName = s.field("Save as preset name (optional)", editingName ?: "")
        if (!keyOnly) {
            body.addView(s.text(if (editingName != null) "Editing saved definition: $editingName. All references use these changes." else
                "Actions run in numbered order. A saved preset stays linked wherever it is used."))
            body.addView(presetName)
            if (editingName != null) body.addView(s.button("Use an inline copy").apply {
                setOnClickListener { editingName = null; presetName.setText(""); presetName.isEnabled = true; visibility = View.GONE }
            })
            presetName.isEnabled = editingName == null
        }
        val countRow = s.row()
        val count = s.field("Actions", steps.size.toString()).apply {
            inputType = InputType.TYPE_CLASS_NUMBER; gravity = Gravity.CENTER
            contentDescription = "Number of sequential actions"
        }
        val minus = s.button("−").apply { contentDescription = "Remove final action" }
        val plus = s.button("+").apply { contentDescription = "Add an action" }
        countRow.addView(s.text("Actions"), LinearLayout.LayoutParams(0, -2, 1f))
        countRow.addView(minus, LinearLayout.LayoutParams(s.dp(48), s.dp(48)))
        countRow.addView(count, LinearLayout.LayoutParams(s.dp(68), s.dp(48)))
        countRow.addView(plus, LinearLayout.LayoutParams(s.dp(48), s.dp(48)))
        if (!keyOnly) body.addView(countRow)
        val rows = ((context.resources.displayMetrics.heightPixels / context.resources.displayMetrics.density * .25f) / 64).toInt().coerceIn(1, 4)
        val columns = s.row().apply { gravity = Gravity.TOP }
        val grid = HorizontalScrollView(context).apply {
            isFillViewport = false; addView(columns); isHorizontalScrollBarEnabled = true
        }
        body.addView(grid, LinearLayout.LayoutParams(-1, s.dp(rows * 64 + 12)))
        fun render() {
            grid.layoutParams = grid.layoutParams.apply { height = s.dp(minOf(rows, steps.size) * 64 + 12) }
            columns.removeAllViews()
            steps.indices.chunked(rows).forEach { indices ->
                val column = s.column()
                indices.forEach { index ->
                    column.addView(s.button("${index + 1}  ${steps[index]?.let(::summary) ?: "Choose action"}").apply {
                        gravity = Gravity.START or Gravity.CENTER_VERTICAL
                        maxLines = 2; ellipsize = android.text.TextUtils.TruncateAt.END
                        contentDescription = "Action ${index + 1}: ${steps[index]?.let(::summary) ?: "not configured"}"
                        setOnClickListener { choose(s, steps[index], library, keyOnly) { steps[index] = it; render() } }
                    }, LinearLayout.LayoutParams(s.dp(if (steps.size == 1) 260 else 194), s.dp(56)).apply {
                        setMargins(s.dp(2), s.dp(4), s.dp(6), s.dp(4))
                    })
                }
                columns.addView(column)
            }
        }
        fun resize(target: Int): Boolean {
            if (target < 1) { error.text = "Use at least one action"; return false }
            if (target == steps.size) return true
            if (target < steps.size && steps.subList(target, steps.size).any { it != null }) {
                AlertDialog.Builder(context).setTitle("Remove final actions?")
                    .setMessage("Actions ${target + 1}–${steps.size} will be removed from this draft.")
                    .setNegativeButton("Keep", null).setPositiveButton("Remove") { _, _ ->
                        while (steps.size > target) steps.removeAt(steps.lastIndex)
                        count.setText(steps.size.toString()); render()
                    }.show()
                count.setText(steps.size.toString()); return false
            }
            while (steps.size > target) steps.removeAt(steps.lastIndex)
            while (steps.size < target) steps.add(null)
            count.setText(steps.size.toString()); render(); return true
        }
        fun countValue() = count.text.toString().toIntOrNull()?.takeIf { it > 0 }
        minus.setOnClickListener { resize((countValue() ?: steps.size) - 1) }
        plus.setOnClickListener { val n = countValue() ?: steps.size; if (n < Int.MAX_VALUE) resize(n + 1) }
        count.setOnFocusChangeListener { _, focused ->
            if (!focused) {
                val value = countValue()
                if (value == null) error.text = "Enter a positive action count" else resize(value)
            }
        }
        count.setOnEditorActionListener { _, _, _ ->
            val value = countValue()
            if (value == null) error.text = "Enter a positive action count" else resize(value)
            true
        }
        render()
        body.addView(error)
        if (reset != null) body.addView(s.button("Restore default").apply { setOnClickListener {
            steps.clear()
            if (keyOnly) steps.add(reset.steps.filterIsInstance<BindingStep.Key>().firstOrNull())
            else { steps.addAll(reset.steps); if (steps.isEmpty()) steps.add(null) }
            label.setText(reset.label); editingName = null; presetName.setText(""); presetName.isEnabled = true
            count.setText(steps.size.toString()); render()
        } })
        val scroll = s.bounded(body)
        val dialog = s.dialog(title, scroll)
        if (!keyOnly) {
            dialog.setButton(AlertDialog.BUTTON_NEUTRAL, "Clear binding") { _, _ ->
                save(Slot(label.text.toString().ifBlank { initial.label }))
            }
        }
        s.show(dialog)
        dialog.getButton(AlertDialog.BUTTON_NEUTRAL)?.apply { isAllCaps = false; setTextColor(INK) }
        dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener {
            try {
                if (!keyOnly) {
                    val requested = countValue() ?: throw IllegalArgumentException("Enter a positive action count")
                    if (requested != steps.size) { resize(requested); return@setOnClickListener }
                }
                require(steps.none { it == null }) { "Choose an action for every numbered tile" }
                val definition = steps.filterNotNull()
                val name = if (keyOnly) "" else presetName.text.toString().trim()
                val result = if (name.isNotEmpty()) {
                    val existing = library.find(name)
                    require(existing == null || name == editingName) { "Preset already exists. Open its definition to edit it, or choose another name." }
                    library.save(name, definition)
                    listOf(BindingStep.Preset(name))
                } else {
                    library.expand(definition) // Validate the complete sequence before handing it to a caller.
                    definition
                }
                save(Slot(label.text.toString().ifBlank { name.ifBlank { summary(definition.first()) } }, result))
                dialog.dismiss()
            } catch (e: Exception) { error.text = e.message ?: "Could not save binding" }
        }
    }

    private fun summary(step: BindingStep): String = when (step) {
        is BindingStep.Key -> "${KeyCatalog.chordLabel(step.key, step.mods)} · ${step.mode.name.lowercase()}"
        is BindingStep.Text -> "Text: ${step.value.replace('\n', ' ')}"
        is BindingStep.Action -> "Host: ${step.name}"
        is BindingStep.Preset -> "Preset: ${step.name}"
        is BindingStep.Modifier -> "Toggle ${modifierLabel(step.mask)}"
        is BindingStep.Pointer -> "${listOf("Left", "Middle", "Right")[step.button - 1]} pointer · ${step.mode.name.lowercase()}"
        BindingStep.Keyboard -> "Show / hide keyboard"
    }

    private val modifiers = listOf("Ctrl" to 1, "Alt" to 2, "Shift" to 4, "Super" to 8)
    private fun modifierLabel(mask: Int) = modifiers.filter { mask and it.second != 0 }.joinToString("+") { it.first }

    private fun choose(s: Surface, initial: BindingStep?, library: BindingLibrary, keyOnly: Boolean, done: (BindingStep) -> Unit) {
        if (keyOnly) { edit(s, initial as? BindingStep.Key, "Actual key", library, done); return }
        val kinds = listOf("Actual key", "Saved preset", "Text", "Named host action", "Pointer button", "Sticky modifiers", "Keyboard", "System speech-to-text")
        val dialog = AlertDialog.Builder(s.context).setTitle("Choose action").setItems(kinds.toTypedArray()) { _, index ->
            when (index) {
                6 -> done(BindingStep.Keyboard)
                7 -> done(BindingStep.Action("stt"))
                else -> edit(s, initial, kinds[index], library, done)
            }
        }.setNegativeButton("Cancel", null).create()
        s.show(dialog)
    }

    private fun edit(s: Surface, initial: BindingStep?, kind: String, library: BindingLibrary, done: (BindingStep) -> Unit) {
        val body = s.column().apply { setPadding(s.dp(12), s.dp(8), s.dp(12), s.dp(8)) }
        val error = s.text("").apply { setTextColor(0xffffc2b8.toInt()) }
        var result: () -> BindingStep = { BindingStep.Keyboard }
        when (kind) {
            "Actual key" -> {
                val key = initial as? BindingStep.Key
                val groups = KeyCatalog.keys.map { it.group }.distinct()
                val group = s.picker(groups)
                val keys = s.picker(emptyList())
                var choices = emptyList<KeyCatalog.Key>()
                fun update(groupName: String) {
                    choices = KeyCatalog.keys.filter { it.group == groupName }
                    keys.adapter = s.picker(choices.map { it.label }).adapter
                    keys.setSelection(choices.indexOfFirst { it.id == key?.key }.coerceAtLeast(0))
                }
                group.setSelection(groups.indexOfFirst { name -> KeyCatalog.keys.any { it.id == key?.key && it.group == name } }.coerceAtLeast(0))
                update(groups[group.selectedItemPosition])
                group.onItemSelectedListener = object : AdapterView.OnItemSelectedListener {
                    override fun onItemSelected(parent: AdapterView<*>?, view: View?, position: Int, id: Long) { update(groups[position]) }
                    override fun onNothingSelected(parent: AdapterView<*>?) {}
                }
                body.addView(group); body.addView(keys)
                val mode = s.picker(listOf("Tap", "Press / hold", "Release")).apply { setSelection(key?.mode?.ordinal ?: 0) }
                body.addView(mode)
                val mask = maskPicker(s, body, key?.mods ?: 0)
                result = { BindingStep.Key(choices[keys.selectedItemPosition].id, mask(), KeyMode.entries[mode.selectedItemPosition]) }
            }
            "Saved preset" -> {
                val entries = try { library.entries() } catch (e: Exception) { error.text = e.message; emptyList() }
                val picker = s.picker(entries.map { it.name + if (it.builtIn) " (built-in)" else "" })
                picker.setSelection(entries.indexOfFirst { it.name == (initial as? BindingStep.Preset)?.name }.coerceAtLeast(0))
                body.addView(picker)
                body.addView(s.text("References stay live. Changes to the saved definition apply to every button using it."))
                body.addView(s.button("Edit selected definition").apply { setOnClickListener {
                    val entry = entries.getOrNull(picker.selectedItemPosition)
                    if (entry == null) error.text = "No saved presets yet. Save a button with a preset name first."
                    else if (entry.builtIn) error.text = "Built-in presets follow the current tmux prefix. Edit the prefix in settings."
                    else show(s.context, Slot(entry.name, listOf(BindingStep.Preset(entry.name))), library, "Edit ${entry.name}", save = {})
                } })
                result = { BindingStep.Preset(entries.getOrNull(picker.selectedItemPosition)?.name
                    ?: throw IllegalArgumentException("Save a named preset first")) }
            }
            "Text" -> {
                val value = s.field("Text to send", (initial as? BindingStep.Text)?.value ?: "").apply { setSingleLine(false); minLines = 2; maxLines = 4 }
                body.addView(value); result = { BindingStep.Text(value.text.toString()) }
            }
            "Named host action" -> {
                val name = s.field("Configured host action name", (initial as? BindingStep.Action)?.name ?: "")
                body.addView(name); body.addView(s.text("The host maps this name to a program or script. This is not a shell command."))
                result = { BindingStep.Action(name.text.toString().trim()) }
            }
            "Pointer button" -> {
                val pointer = initial as? BindingStep.Pointer
                val button = s.picker(listOf("Left", "Middle", "Right")).apply { setSelection((pointer?.button ?: 1) - 1) }
                val mode = s.picker(listOf("Click", "Press / hold", "Release")).apply { setSelection(pointer?.mode?.ordinal ?: 0) }
                body.addView(button); body.addView(mode)
                result = { BindingStep.Pointer(button.selectedItemPosition + 1, KeyMode.entries[mode.selectedItemPosition]) }
            }
            "Sticky modifiers" -> {
                body.addView(s.text("Toggle modifiers for subsequent input."))
                val mask = maskPicker(s, body, (initial as? BindingStep.Modifier)?.mask ?: 1)
                result = { BindingStep.Modifier(mask()) }
            }
        }
        body.addView(error)
        val dialog = s.dialog(kind, s.bounded(body)); s.show(dialog)
        dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener {
            try {
                val step = result(); SlotCodec.validate(step)
                if (step is BindingStep.Preset) library.expand(listOf(step))
                done(step); dialog.dismiss()
            } catch (e: Exception) { error.text = e.message ?: "Choose a valid action" }
        }
    }

    private fun maskPicker(s: Surface, body: LinearLayout, initial: Int): () -> Int {
        val values = (0..15).toList()
        val picker = s.picker(values.map { if (it == 0) "No modifiers" else modifierLabel(it) }).apply { setSelection(initial.coerceIn(0, 15)) }
        body.addView(picker)
        return { picker.selectedItemPosition }
    }
}
