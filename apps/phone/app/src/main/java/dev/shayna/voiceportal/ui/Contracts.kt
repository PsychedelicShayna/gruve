package dev.shayna.voiceportal.ui

import android.content.Context
import android.content.SharedPreferences
import android.view.View
import dev.shayna.voiceportal.BindingLibrary
import dev.shayna.voiceportal.Computers
import dev.shayna.voiceportal.Detent
import dev.shayna.voiceportal.FaceId
import dev.shayna.voiceportal.MicControl
import dev.shayna.voiceportal.MicFix
import dev.shayna.voiceportal.MicSnapshot
import dev.shayna.voiceportal.Remote
import dev.shayna.voiceportal.Slot
import dev.shayna.voiceportal.UiState

/*
 * How the parts of the screen talk to each other.
 *
 * All state is behind [Host], and MainActivity is the only one that changes what the screen shows. A
 * view keeps no copy: it asks for a change through [Host], is told that something changed, and then
 * reads what it needs again. Every call here happens on the main thread.
 *
 * FaceId, Detent, TapMode and StripSide are in UiChoices.kt in the package above this one, because
 * the saved state uses them too.
 */

/**
 * One of the four contents of the deck. It builds its views once, and [DeckView] places them.
 *
 * [DeckView] gives both views the width of the deck without [Theme.SIDE] on each side, and leaves
 * [Theme.GAP] under [primary]. The views have no outer margins of their own. When selected keys lie at
 * their edge, they need clipChildren = false.
 */
interface Face {
    val id: FaceId

    /** For the grabber, for example the name of the page. Read again after every [refresh]. */
    val title: String

    /** The bottom row. It is visible whenever the deck is not closed, and stays where it is. */
    val primary: View

    /** What appears above [primary] when the deck is open. [DeckView] puts it into a scrolling area, so it only needs its own height. */
    val more: View

    /** The most that [more] may take before it scrolls, in dp. */
    val moreHeight: Float get() = 300f

    /** With more than one page the grabber shows dots, and a swipe along it calls [turnPage]. */
    val pageCount: Int get() = 1
    /** From 0. */
    val page: Int get() = 0

    /** One page forward (1) or back (-1), past the end to the other end. The face remembers the page and refreshes itself. [DeckView] then reads [title] and [page] again. */
    fun turnPage(step: Int) {}

    /**
     * Read everything again: layout, settings, computer, selection, edit mode. Called before the face
     * is shown and after every change while it is visible. A face that is not visible hears nothing
     * and is refreshed when it comes back. It can run during a touch, so change views in place where
     * a finger may be down, and rebuild only if the number or order of things changed.
     */
    fun refresh()

    /** The link to the computer or the modifiers changed. Comes with every key that uses up a modifier, so it has to be quick. */
    fun onRemoteChanged() {}

    /** Comes up to twice a second while the microphone runs. Change texts in place. */
    fun onMicChanged(mic: MicSnapshot) {}

    /** This is now the face of the deck and the app is in front. The deck may still be closed. */
    fun onShown() {}
    /** Another face took over, or the app went to the background. Stop drawing and moving. */
    fun onHidden() {}

    /** A tap on the title in edit mode. True if the face did something with it, such as opening the settings of the page. */
    fun onTitleTap(): Boolean = false
}

/** What the binding sheet is asked to do. */
class BindingRequest(
    /** "Bind “Esc”" */
    val title: String,
    /** The binding as it is. Without steps for a new one. */
    val slot: Slot,
    /** For "Reset to default". Null if there is none, and then the button for it is not shown. */
    val reset: Slot? = null,
    /** Only a single key, with modifiers if wanted, and no label to edit. For the tmux prefix. */
    val keyOnly: Boolean = false,
    /** "Remove" for the place this binding is in. Null if it cannot be removed. */
    val onRemove: (() -> Unit)? = null,
    /** Called once with the finished binding, and not at all if the user goes back. */
    val onResult: (Slot) -> Unit,
)

/**
 * The activity, as the views see it. Views get it in their constructor and use nothing else of the
 * activity.
 */
interface Host {
    /** For creating views. Its theme is the one of the app. */
    val context: Context

    // ------------------------------------------------- the parts without views

    /** The one preferences file, "settings". Prefer [ui], [edit] and [computers] where they cover it. */
    val prefs: SharedPreferences

    /** Saved settings of screen and pointer. Call [refresh] after changing one. Do not set [UiState.face] or [UiState.detent]: use [showFace] and [setDetent]. */
    val ui: UiState

    /**
     * The link to the computer: pointer, wheel, buttons, state. Run bindings through [press], [release]
     * and [fire] instead of calling it directly.
     */
    val remote: Remote

    /** The microphone. Start it through [startMic], which can ask for permission. Everything else can be called directly. */
    val mic: MicControl

    /** Saved and built-in presets, for the binding sheet. */
    val library: BindingLibrary

    /** The layouts to draw, the selection, undo, and every change of a layout. The stores behind it are its business. */
    val edit: EditSession

    /** For reading, and for changes that leave the active computer alone. Everything else goes through [changeComputer]. */
    val computers: Computers

    // --------------------------------------------------- what the screen shows

    val face: FaceId
    /** In landscape always OPEN. */
    val detent: Detent
    /** The phone keyboard belongs to the computer now: the deck shows the modifier row and "Typing on …". */
    val typing: Boolean
    /** Taps select and drags move. Nothing reaches the computer. */
    val editing: Boolean
    /** Pad on the left, deck and tabs in a column on the right. Can change while the views live on. */
    val landscape: Boolean
    /** At least part of the active computer is set up. If not, "Pair a computer" is the only useful thing to offer. */
    val hasComputer: Boolean
    /** The old Voice Portal app is installed and enabled. Two recorders can silence each other. */
    val legacyApp: Boolean
    /** "2.0.0" */
    val version: String

    /** Reads everything again and redraws. Call it after changing a setting that another part shows or uses. */
    fun refresh()

    /**
     * Brings a face to the front. [detent] null keeps the height, but a closed deck shows at least its
     * bottom row. Ends typing. Ignored in edit mode.
     */
    fun showFace(face: FaceId, detent: Detent? = null)

    /** The deck was dragged or tapped to this height. [DeckView] calls it when the finger lifts, and is then told to move there. */
    fun setDetent(detent: Detent)

    /** Opens the phone keyboard for typing on the computer. Not in edit mode. */
    fun startTyping()
    fun stopTyping()

    /** Edit mode, with [selection] selected if there is one. Whatever the fingers held on the computer is let go. If it is on already, this only selects. */
    fun startEditing(selection: Selection? = null)
    /** Saves and leaves. */
    fun stopEditing()

    // --------------------------------------------------------------- bindings

    /**
     * A finger went down on a key: runs its binding, and repeats it if it is one that repeats, until
     * [release]. Text that the phone keyboard is still composing goes out first. False if nothing was
     * sent; the user has been told why.
     */
    fun press(slot: Slot): Boolean
    /** The finger left the key. Harmless if nothing repeats. */
    fun release(slot: Slot)
    /** Runs a binding once, for things that act on the lift. */
    fun fire(slot: Slot): Boolean

    /** Sends what the phone keyboard is still composing. The trackpad calls it before a pointer button, because a click can move the text cursor on the computer. */
    fun commitTyping()

    // ----------------------------------------------------------------- sheets

    /** Opens a sheet from the bottom, or a further level if one is open. Ends typing. */
    fun openSheet(sheet: Sheet)
    /** Closes all levels at once. */
    fun closeSheets()

    /** Opens the binding sheet for something that is not a [Selection]. */
    fun openBinding(request: BindingRequest)
    /** Opens the binding sheet for a place, with the right title and default, and puts the result there. Works in and out of edit mode. */
    fun editBinding(selection: Selection)

    // --------------------------------------------------------------- messages

    /** A sentence in a bubble above the tabs, for about three seconds. For results and for why something did not work. */
    fun toast(text: String)
    /** A few quiet words at the top of the trackpad. They fade, unless [keep] is set: then they stay until the next hint or until edit mode ends. */
    fun hint(text: String, keep: Boolean = false)

    // ------------------------------------------------- computer and microphone

    /** Opens the QR scanner. Tells the user to stop the microphone first if it runs. */
    fun startPairing()
    /** Closes the introduction of the first run without pairing. It comes back at the next start. */
    fun skipPairing()

    /**
     * Changes which computer is active, or the details of the active one. Ends the link, runs [change],
     * connects again and refreshes the screen. If the address, port, token or pin of the microphone is
     * another one afterwards, a running microphone is stopped, the user is told, and it does not start
     * by itself. It goes on if only the remote input changed.
     *
     *     host.changeComputer { select("laptop") }
     *
     * After details were entered by hand, call [resumeMic] as well. A new name needs none of this: call
     * [Computers.rename] and [refresh]. Do not select the active computer again, because [Computers.select]
     * switches the microphone off for the next start.
     */
    fun changeComputer(change: Computers.() -> Unit)

    /** The user wants the microphone. Asks for permission if it is missing, and says what is in the way otherwise. */
    fun startMic()
    /** Starts it only if it was on when the user last decided, and asks for permission if it is missing. */
    fun resumeMic()
    /** Does what the button of a [dev.shayna.voiceportal.MicProblem] promises. */
    fun fixMic(fix: MicFix)

    /** Sends the text on the phone's clipboard to the computer, which pastes it by the saved method. */
    fun sendClipboard()
}
