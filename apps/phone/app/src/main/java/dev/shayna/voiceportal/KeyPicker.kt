package dev.shayna.voiceportal

import android.app.Dialog
import android.content.Context
import android.view.Gravity
import android.view.ViewGroup.LayoutParams.*
import android.widget.*

/** Rows contain wire IDs, never Android key codes. Keep every supported key reachable. */
internal object KeyRows {
    private fun row(s: String) = s.map { it - 'A' + 1 }
    val sections = linkedMapOf(
        "US keyboard" to listOf((28..36).toList() + 27, row("QWERTYUIOP"), row("ASDFGHJKL"), row("ZXCVBNM"), listOf(61,60,59,62)),
        "Symbols" to listOf(listOf(80,67,83,71,72,77), listOf(65,78,85,68,69),
            (89..96).toList() + listOf(75,76), listOf(81,82,84,73,74,70), listOf(66,79,86,87,88)),
        "Navigation" to listOf(listOf(57,49,55),listOf(58,50,56),listOf(53),listOf(51,54,52),listOf(63,64,59,61,62,60)),
        "Function" to ((37..48).toList() + (97..108)).chunked(4),
        "Keypad" to listOf(listOf(120,139,138,137),listOf(133,134,135,136),listOf(130,131,132),
            listOf(127,128,129,141),listOf(126,140,142,143),listOf(144,148,150),listOf(146,154,147),
            listOf(145,149,151), listOf(152,153)),
        "Modifiers and system" to (109..125).chunked(3),
        "Media and hardware" to (155..184).chunked(3)
    )
    val off = listOf("Insert","End","Down","PgDn","Left","Begin","Right","Home","Up","PgUp")
}

internal fun showKeyPicker(context: Context, send: (KeyCatalog.Key) -> Unit) {
    fun dp(n: Int) = (n * context.resources.displayMetrics.density).toInt()
    val dialog = Dialog(context, R.style.Sheet)
    val body = LinearLayout(context).apply { orientation = LinearLayout.VERTICAL }
    fun button(label: String, action: () -> Unit) = Button(context).apply {
        setBackgroundResource(R.drawable.border_key)
        text = label
        isAllCaps = false
        textSize = 14f
        minWidth = dp(48)
        minimumWidth = dp(48)
        minimumHeight = dp(54)
        setPadding(dp(6), 0, dp(6), 0)
        setOnClickListener { action() }
    }
    val scroll = ScrollView(context).apply { addView(body) }
    val content = LinearLayout(context).apply {
        orientation = LinearLayout.VERTICAL
        addView(scroll, LinearLayout.LayoutParams(MATCH_PARENT, 0, 1f))
    }
    var section: String? = null
    lateinit var render: (String?) -> Unit
    fun back() { if (section == null) dialog.dismiss() else render(null) }
    val up = button("Close") { back() }
    content.addView(up, MATCH_PARENT, dp(56))
    render = { name ->
        section = name
        body.removeAllViews()
        up.text = if (name == null) "Close" else "‹  All keys"
        if (name == null) {
            KeyRows.sections.keys.forEach { title ->
                body.addView(button(title) { render(title) }, MATCH_PARENT, dp(56))
            }
        } else {
            val rows = LinearLayout(context).apply { orientation = LinearLayout.VERTICAL }
            for (ids in KeyRows.sections.getValue(name)) {
                val row = LinearLayout(context).apply { gravity = Gravity.CENTER }
                for (id in ids) {
                    val key = KeyCatalog.keys.first { it.id == id }
                    val label = when (id) {
                        in 126..135 -> "KP${id-126}\n${KeyRows.off[id-126]}"
                        140 -> "KP .\nDelete"
                        in 136..154 -> key.label.replace("Numpad ", "KP ")
                        in 65..96 -> "${key.label}\n${key.keysym}"
                        else -> key.label
                    }
                    row.addView(button("$label\n#$id") { send(key) }.apply {
                        contentDescription = "$label, ${key.keysym}, key $id"
                    }, LinearLayout.LayoutParams(if (name == "Keypad") dp(88) else WRAP_CONTENT, dp(80)).apply {
                        setMargins(dp(2), dp(2), dp(2), dp(2))
                    })
                }
                rows.addView(row, MATCH_PARENT, WRAP_CONTENT)
            }
            body.addView(HorizontalScrollView(context).apply {
                isFillViewport = true
                addView(rows)
            })
        }
        scroll.scrollTo(0,0)
    }
    render(null)
    dialog.setContentView(content)
    dialog.setOnKeyListener { _, code, event ->
        if (code != android.view.KeyEvent.KEYCODE_BACK) false else {
            if (event.action == android.view.KeyEvent.ACTION_UP) back()
            true
        }
    }
    dialog.show()
    dialog.window?.apply {
        setGravity(Gravity.BOTTOM)
        setLayout(MATCH_PARENT, (context.resources.displayMetrics.heightPixels * .72f).toInt())
    }
}
