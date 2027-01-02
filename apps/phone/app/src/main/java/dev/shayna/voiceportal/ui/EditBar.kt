package dev.shayna.voiceportal.ui

import android.annotation.SuppressLint
import android.graphics.Canvas
import android.graphics.Paint
import android.view.Gravity
import android.widget.LinearLayout

/** Takes the place of the tabs in edit mode, so that the tools are where the thumb is. */
@SuppressLint("ViewConstructor")
class EditBar(private val host: Host) : LinearLayout(host.context) {
    private val undo = tool("Undo") { host.edit.undo() }
    private val redo = tool("Redo") { host.edit.redo() }
    private val bind = tool("Bind") { host.edit.selection?.let(host::editBinding) }
    private val back = tool("To back") { host.edit.sendBack() }
    private val delete = tool("Delete") { host.edit.delete() }
    private val edge = Paint().apply { color = Theme.PANEL_LINE }

    init {
        setBackgroundColor(Theme.PANEL)
        gravity = Gravity.CENTER_VERTICAL
        setPadding(px(4f), 0, px(4f), 0)
        tool("Done") { host.stopEditing() }.look = Look.PRIMARY
        refresh()
    }

    private fun tool(name: String, act: () -> Unit) = KeyButton(context).apply {
        label = name
        textSize = Theme.TEXT_CHIP
        // The whole height of the bar takes the touch, and the gaps between the tools do too.
        paintedHeight = 42f
        onPress = act
        this@EditBar.addView(this, LayoutParams(0, LayoutParams.MATCH_PARENT, 1f).apply { setMargins(px(2f), 0, px(2f), 0) })
    }

    fun refresh() {
        val edit = host.edit
        undo.isEnabled = edit.canUndo
        redo.isEnabled = edit.canRedo
        bind.isEnabled = edit.selection != null
        back.isEnabled = edit.canSendBack
        delete.isEnabled = edit.canDelete
    }

    override fun dispatchDraw(canvas: Canvas) {
        super.dispatchDraw(canvas)
        canvas.drawRect(0f, 0f, width.toFloat(), dp(1f), edge)
    }
}
