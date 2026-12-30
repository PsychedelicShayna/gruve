package dev.shayna.voiceportal.ui

import dev.shayna.voiceportal.Detent
import dev.shayna.voiceportal.FaceId

/**
 * What the screen shows, and how one tap leads from one state to the next. It knows no views, so that
 * protocol-test can check it. MainActivity holds the current one and draws it.
 *
 * [typing] and [detent] are independent: the deck comes back to its height when the phone keyboard
 * goes away.
 */
data class ScreenState(
    val face: FaceId = FaceId.KEYS,
    val detent: Detent = Detent.PEEK,
    /** The height that a tap on the active tab brings back. Never CLOSED. */
    val lastOpen: Detent = if (detent == Detent.CLOSED) Detent.PEEK else detent,
    val typing: Boolean = false,
    val editing: Boolean = false,
) {
    /** The deck came to rest at this height. */
    fun settle(to: Detent) = copy(detent = to, lastOpen = if (to == Detent.CLOSED) lastOpen else to)

    /** The active tab folds the deck or pulls it up again. Another tab always leaves something to see. */
    fun tapTab(tab: FaceId) = if (tab == face) settle(if (detent == Detent.CLOSED) lastOpen else Detent.CLOSED)
        else copy(face = tab).settle(if (detent == Detent.CLOSED) Detent.PEEK else detent)

    /** Something other than a tab asks for a face. Null for [to] keeps the height, unless nothing would show. */
    fun show(wanted: FaceId, to: Detent?) =
        copy(face = wanted, typing = false).settle(to ?: if (detent == Detent.CLOSED) Detent.PEEK else detent)

    /** Nothing can be typed while the layout is being changed. */
    fun type(on: Boolean) = if (on && editing) this else copy(typing = on)

    /** Only Keys and Voice have something to edit in the deck. */
    fun edit(on: Boolean) = if (!on) copy(editing = false)
        else copy(editing = true, typing = false, face = if (face == FaceId.VOICE) face else FaceId.KEYS)
            .settle(if (detent == Detent.CLOSED) Detent.PEEK else detent)

    /**
     * What the Back key does when no sheet is open. Null means that it is Android's turn. In landscape
     * the deck is always open, so [folds] is false there.
     */
    fun back(folds: Boolean): ScreenState? = when {
        editing -> edit(false)
        typing -> type(false)
        folds && detent == Detent.OPEN -> settle(Detent.PEEK)
        else -> null
    }
}

/** Where a tap on the grabber leads: closed, bottom row, open, bottom row. */
fun Detent.tapped() = if (this == Detent.PEEK) Detent.OPEN else Detent.PEEK
