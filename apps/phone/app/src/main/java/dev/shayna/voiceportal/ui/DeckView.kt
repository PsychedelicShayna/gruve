// STUB: replaced by lane deck
package dev.shayna.voiceportal.ui

import android.annotation.SuppressLint
import android.view.Gravity
import android.view.ViewGroup
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.ScrollView
import dev.shayna.voiceportal.Detent
import dev.shayna.voiceportal.FaceId
import dev.shayna.voiceportal.RemoteKeyboardView

/**
 * The drawer under the trackpad: a grabber, and the [Face] of [Host.face] at the height of [Host.detent].
 *
 * It keeps no state of its own except a drag. [refresh] reads face, detent, typing, editing and
 * landscape from [Host] and shows that. It animates when the height changed since the last time.
 *
 * Height: measured with AT_MOST (portrait) it takes what it needs. That is the grabber for CLOSED,
 * plus [Face.primary] for PEEK, plus [Face.more] up to [Face.moreHeight] for OPEN. During a drag it
 * takes the height of the finger and calls requestLayout with every move. Measured with EXACTLY
 * (landscape) it fills that height, and [Face.more] gets whatever the rest leaves. It never gets more
 * than it is given: then [Face.more] scrolls earlier.
 *
 * When the finger lifts it calls [Host.setDetent] with the height to snap to, and gets [refresh] in any
 * case, also if that is the height it had. A tap on the grabber does the same with [tapped]. In
 * landscape there is nothing to drag. A swipe along the grabber calls [Face.turnPage], also in
 * landscape. In edit mode a tap on the title goes to [Face.onTitleTap] first.
 *
 * While [Host.typing] it shows [editor], the primary row of the Keys face whatever [Host.face] is, the
 * title "Typing on <computer>" and a control "Hide" that calls [Host.stopTyping], and nothing else.
 * The rail is hidden then, and below the deck is the phone keyboard.
 *
 * It draws its own surface: [Theme.PANEL] with [Theme.PANEL_LINE] and round upper corners of
 * [Theme.RADIUS_DECK]. What shows behind the corners is painted by [Shell].
 */
@SuppressLint("ViewConstructor")
class DeckView(private val host: Host, private val faces: Map<FaceId, Face>) : FrameLayout(host.context) {
    /**
     * Takes the text of the phone keyboard. MainActivity connects it, and opens and closes the keyboard
     * right after [refresh]. The deck only has to have it on the screen while typing, because a hidden
     * view cannot have a keyboard, and to have it gone otherwise. It shows what is being composed.
     */
    val editor = RemoteKeyboardView(context)

    private val title = words(context, medium = true).apply { gravity = Gravity.CENTER_VERTICAL }
    private val more = FrameLayout(context)
    private val primary = FrameLayout(context)

    init {
        background = Theme.surface(context, Theme.PANEL, Theme.PANEL_LINE, 0f)
        addView(LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(px(Theme.SIDE), 0, px(Theme.SIDE), px(Theme.GAP))
            addView(title, LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, px(Theme.GRABBER_HEIGHT)))
            addView(editor, LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, px(30f)))
            addView(ScrollView(context).apply { addView(more) }, LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT, 1f))
            addView(primary, LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT))
        }, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
        title.setOnClickListener {
            if (host.typing) host.stopTyping()
            else if (!(host.editing && faces.getValue(host.face).onTitleTap()))
                host.setDetent(host.detent.tapped())
        }
    }

    /** Something that [Host] knows has changed. */
    fun refresh() {
        val typing = host.typing
        val face = faces.getValue(if (typing) FaceId.KEYS else host.face)
        title.text = if (typing) "Typing on ${host.computers.current} · Hide" else face.title
        editor.visibility = if (typing) VISIBLE else GONE
        hold(primary, face.primary.takeIf { typing || host.detent != Detent.CLOSED })
        hold(more, face.more.takeIf { !typing && host.detent == Detent.OPEN })
    }

    private fun hold(place: ViewGroup, view: android.view.View?) {
        if (place.getChildAt(0) === view) return
        place.removeAllViews()
        if (view == null) return
        (view.parent as? ViewGroup)?.removeView(view)
        place.addView(view)
    }
}
