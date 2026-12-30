package dev.shayna.voiceportal

import android.content.Context
import android.graphics.Canvas
import android.text.Editable
import android.text.InputType
import android.text.TextUtils
import android.view.KeyCharacterMap
import android.view.KeyEvent
import android.view.View
import android.view.inputmethod.BaseInputConnection
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.ExtractedText
import android.view.inputmethod.ExtractedTextRequest
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import dev.shayna.voiceportal.ui.Theme
import dev.shayna.voiceportal.ui.cut
import dev.shayna.voiceportal.ui.dp
import dev.shayna.voiceportal.ui.drawMiddle
import kotlin.math.roundToInt

/**
 * A real IME editor whose only local text is uncommitted composition, never a send queue. It shows
 * [title] and under it the word that the keyboard is still composing.
 */
class RemoteKeyboardView(context: Context) : View(context) {
    var onTextCommitted: (String) -> Boolean = { false }
    var onKey: (Int, Int) -> Boolean = { _, _ -> false }
    /**
     * Whether a letter goes out as soon as it is typed. Keyboards such as Gboard compose a word first
     * and commit it at the space. With a modifier on, the first letter has to become the chord.
     */
    var sendAtOnce: () -> Boolean = { false }

    /** Where the text goes, for example "Typing on laptop". */
    var title = ""
        set(value) {
            if (field == value) return
            field = value
            contentDescription = "$value. Tap to open the phone keyboard."
            invalidate()
        }

    private val pending = Editable.Factory.getInstance().newEditable("")
    private val heading = Theme.textPaint(context, Theme.TEXT_CHIP, Theme.MUTED, Theme.MEDIUM)
    private val composed = Theme.textPaint(context, Theme.TEXT_BODY, Theme.INK)
    private val quiet = Theme.textPaint(context, Theme.TEXT_SMALL, Theme.DIM)
    private val imm get() = context.getSystemService(InputMethodManager::class.java)
    private var connection: RemoteConnection? = null

    init {
        isFocusable = true
        isFocusableInTouchMode = true
        importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_YES
        android.text.Selection.setSelection(pending, 0)
        setOnClickListener { showKeyboard() }
    }

    fun showKeyboard() {
        pendingShow = true
        post { tryShow() }
    }

    private var pendingShow = false

    override fun onWindowFocusChanged(hasWindowFocus: Boolean) {
        super.onWindowFocusChanged(hasWindowFocus)
        if (hasWindowFocus && pendingShow) post { tryShow() }
    }

    private fun tryShow() {
        if (!pendingShow || !isShown || !hasWindowFocus()) return
        requestFocus()
        if (android.os.Build.VERSION.SDK_INT >= 30) {
            windowInsetsController?.show(android.view.WindowInsets.Type.ime())
        } else imm.showSoftInput(this, InputMethodManager.SHOW_IMPLICIT)
        pendingShow = false
    }

    fun finishComposition(): Boolean = connection?.finishComposingText() ?: true

    fun hideKeyboard() {
        pendingShow = false
        // Dismissing the editor accepts its current prediction, just like a native text field.
        connection?.finishComposingText()
        imm.hideSoftInputFromWindow(windowToken, 0)
    }

    override fun onCheckIsTextEditor(): Boolean = true

    override fun onCreateInputConnection(outAttrs: EditorInfo): InputConnection {
        outAttrs.inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE or
            InputType.TYPE_TEXT_FLAG_AUTO_CORRECT
        outAttrs.imeOptions = EditorInfo.IME_ACTION_NONE or EditorInfo.IME_FLAG_NO_EXTRACT_UI or
            EditorInfo.IME_FLAG_NO_FULLSCREEN
        outAttrs.initialSelStart = pending.selectionStart()
        outAttrs.initialSelEnd = pending.selectionEnd()
        return RemoteConnection().also { connection = it }
    }

    /** Two lines, which grow with the text size of the phone. */
    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val wanted = maxOf(dp(Theme.TOUCH), (heading.textSize + composed.textSize) * 1.5f + dp(8f)).roundToInt()
        setMeasuredDimension(getDefaultSize(0, widthMeasureSpec), resolveSize(wanted, heightMeasureSpec))
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        val left = dp(14f)
        val room = (width - left - dp(8f)).coerceAtLeast(0f)
        val half = (height - dp(8f)) / 4f
        canvas.drawMiddle(heading.cut(title, room), left, height / 2f - half, heading)
        if (pending.isEmpty()) canvas.drawMiddle(quiet.cut("Words go out when they are finished", room), left, height / 2f + half, quiet)
        // What was typed last is the interesting end.
        else canvas.drawMiddle(TextUtils.ellipsize(pending.toString(), composed, room, TextUtils.TruncateAt.START).toString(),
            left, height / 2f + half, composed)
    }

    override fun onKeyDown(keyCode: Int, event: KeyEvent): Boolean = dispatchRemoteKey(event) ||
        super.onKeyDown(keyCode, event)

    override fun onKeyUp(keyCode: Int, event: KeyEvent): Boolean =
        keyCode != KeyEvent.KEYCODE_BACK && keyCode != KeyEvent.KEYCODE_VOLUME_UP &&
            keyCode != KeyEvent.KEYCODE_VOLUME_DOWN || super.onKeyUp(keyCode, event)

    private fun dispatchRemoteKey(event: KeyEvent): Boolean {
        if (event.action == KeyEvent.ACTION_UP) return true
        if (event.action == KeyEvent.ACTION_MULTIPLE) {
            return event.characters?.let(onTextCommitted) ?: false
        }
        if (event.action != KeyEvent.ACTION_DOWN) return false
        val mods = (if (event.isCtrlPressed) 1 else 0) or
            (if (event.isAltPressed) 2 else 0) or
            (if (event.isShiftPressed) 4 else 0) or
            (if (event.isMetaPressed) 8 else 0)
        val key = when (event.keyCode) {
            KeyEvent.KEYCODE_DEL -> 59
            KeyEvent.KEYCODE_FORWARD_DEL -> 58
            KeyEvent.KEYCODE_ENTER, KeyEvent.KEYCODE_NUMPAD_ENTER -> 62
            KeyEvent.KEYCODE_TAB -> 61
            KeyEvent.KEYCODE_ESCAPE -> 63
            KeyEvent.KEYCODE_DPAD_LEFT -> 51
            KeyEvent.KEYCODE_DPAD_RIGHT -> 52
            KeyEvent.KEYCODE_DPAD_UP -> 53
            KeyEvent.KEYCODE_DPAD_DOWN -> 54
            KeyEvent.KEYCODE_MOVE_HOME -> 49
            KeyEvent.KEYCODE_MOVE_END -> 50
            KeyEvent.KEYCODE_PAGE_UP -> 55
            KeyEvent.KEYCODE_PAGE_DOWN -> 56
            KeyEvent.KEYCODE_INSERT -> 57
            KeyEvent.KEYCODE_MENU -> 64
            KeyEvent.KEYCODE_SPACE -> 60
            in KeyEvent.KEYCODE_A..KeyEvent.KEYCODE_Z -> event.keyCode - KeyEvent.KEYCODE_A + 1
            in KeyEvent.KEYCODE_0..KeyEvent.KEYCODE_9 -> event.keyCode - KeyEvent.KEYCODE_0 + 27
            in KeyEvent.KEYCODE_F1..KeyEvent.KEYCODE_F12 -> event.keyCode - KeyEvent.KEYCODE_F1 + 37
            else -> {
                val printable = event.getUnicodeChar(event.metaState and
                    (KeyEvent.META_CTRL_MASK or KeyEvent.META_ALT_MASK or KeyEvent.META_META_MASK).inv())
                if (printable in 1..Char.MAX_VALUE.code)
                    KeyCatalog.characterKey(printable.toChar())?.first ?: 0 else 0
            }
        }
        if ((key == 59 || key == 58) && mods == 0 && pending.isNotEmpty()) {
            val start = minOf(pending.selectionStart(), pending.selectionEnd())
            val end = maxOf(pending.selectionStart(), pending.selectionEnd())
            if (start != end) {
                pending.delete(start, end)
                android.text.Selection.setSelection(pending, start)
                changed()
                return true
            }
            return if (key == 59) connection?.deleteSurroundingTextInCodePoints(1, 0) ?: false
                else connection?.deleteSurroundingTextInCodePoints(0, 1) ?: false
        }
        connection?.finishComposingText()
        // Printable keys are Unicode text, unless an actual shortcut modifier is armed.
        val unicode = event.unicodeChar
        if (unicode > 0 && unicode and KeyCharacterMap.COMBINING_ACCENT == 0 &&
            event.keyCode != KeyEvent.KEYCODE_ENTER && event.keyCode != KeyEvent.KEYCODE_NUMPAD_ENTER &&
            event.keyCode != KeyEvent.KEYCODE_TAB && mods and (1 or 2 or 8) == 0) {
            return onTextCommitted(String(Character.toChars(unicode)))
        }
        return if (key != 0) onKey(key, mods) else false
    }

    private fun Editable.selectionStart(): Int = android.text.Selection.getSelectionStart(this).coerceAtLeast(0)
    private fun Editable.selectionEnd(): Int = android.text.Selection.getSelectionEnd(this).coerceAtLeast(0)

    private fun changed() {
        imm.updateSelection(this, pending.selectionStart(), pending.selectionEnd(),
            BaseInputConnection.getComposingSpanStart(pending), BaseInputConnection.getComposingSpanEnd(pending))
        invalidate()
    }

    private inner class RemoteConnection : BaseInputConnection(this@RemoteKeyboardView, true) {
        override fun getEditable(): Editable = pending

        override fun getExtractedText(request: ExtractedTextRequest?, flags: Int): ExtractedText =
            ExtractedText().apply {
                text = pending.toString()
                startOffset = 0
                partialStartOffset = -1
                partialEndOffset = -1
                selectionStart = pending.selectionStart()
                selectionEnd = pending.selectionEnd()
            }

        override fun commitText(text: CharSequence?, newCursorPosition: Int): Boolean {
            super.commitText(text, newCursorPosition)
            return flushCommitted()
        }

        override fun setComposingText(text: CharSequence?, newCursorPosition: Int): Boolean {
            val result = super.setComposingText(text, newCursorPosition)
            if (pending.isNotEmpty() && sendAtOnce()) {
                val sent = finishComposingText()
                // The keyboard still believes it is composing that letter and would type it again
                // in front of the next word. A restart makes it forget.
                post { imm.restartInput(this@RemoteKeyboardView) }
                return sent
            }
            changed()
            return result
        }

        override fun setComposingRegion(start: Int, end: Int): Boolean {
            val result = super.setComposingRegion(start, end)
            changed()
            return result
        }

        override fun finishComposingText(): Boolean {
            super.finishComposingText()
            return flushCommitted()
        }

        private fun flushCommitted(): Boolean {
            if (pending.isEmpty()) {
                changed()
                return true
            }
            val text = pending.toString()
            // Clear before delivery: a failed transport must never replay text on reconnect.
            pending.clear()
            android.text.Selection.setSelection(pending, 0)
            changed()
            return if (text == "\n" || text == "\r\n") onKey(62, 0) else onTextCommitted(text)
        }

        override fun setSelection(start: Int, end: Int): Boolean {
            if (start !in 0..pending.length || end !in 0..pending.length) return false
            val result = super.setSelection(start, end)
            changed()
            return result
        }

        override fun deleteSurroundingText(beforeLength: Int, afterLength: Int): Boolean =
            deleteAround(beforeLength, afterLength, false)

        override fun deleteSurroundingTextInCodePoints(beforeLength: Int, afterLength: Int): Boolean =
            deleteAround(beforeLength, afterLength, true)

        private fun deleteAround(before: Int, after: Int, codePoints: Boolean): Boolean {
            if (before < 0 || after < 0) return false
            val start = minOf(pending.selectionStart(), pending.selectionEnd())
            val end = maxOf(pending.selectionStart(), pending.selectionEnd())
            val availableBefore = if (codePoints) Character.codePointCount(pending, 0, start) else start
            val availableAfter = if (codePoints) Character.codePointCount(pending, end, pending.length) else pending.length - end
            // Delete inside local composition, not outside its composing span as Base does.
            val deleteStart = if (codePoints) Character.offsetByCodePoints(pending, start, -minOf(before, availableBefore))
                else (start - before).coerceAtLeast(0)
            val deleteEnd = if (codePoints) Character.offsetByCodePoints(pending, end, minOf(after, availableAfter))
                else (end + after.toLong()).coerceAtMost(pending.length.toLong()).toInt()
            if (deleteEnd > end) pending.delete(end, deleteEnd)
            if (deleteStart < start) pending.delete(deleteStart, start)
            android.text.Selection.setSelection(pending, deleteStart, end - (start - deleteStart))
            changed()
            var accepted = true
            repeat((before - availableBefore).coerceAtLeast(0)) { if (!onKey(59, 0)) accepted = false }
            repeat((after - availableAfter).coerceAtLeast(0)) { if (!onKey(58, 0)) accepted = false }
            return accepted
        }

        override fun sendKeyEvent(event: KeyEvent): Boolean = dispatchRemoteKey(event)

        override fun performEditorAction(actionCode: Int): Boolean {
            val committed = finishComposingText()
            return onKey(62, 0) && committed
        }

        override fun closeConnection() {
            // A restart, rotation or focus transfer cancels composition; it does not type it.
            if (connection !== this) return
            pending.clear()
            android.text.Selection.setSelection(pending, 0)
            connection = null
            super.closeConnection()
            changed()
        }
    }
}
