package dev.shayna.voiceportal

import android.test.AndroidTestCase

/** Without a connection. Sending is covered by protocol-test. */
class RemoteTest : AndroidTestCase() {
    private val messages = mutableListOf<String>()
    private val actions = mutableListOf<PhoneAction>()
    private val hooks = object : RemoteHooks {
        override fun onRemoteChanged() {}
        override fun onRemoteMessage(text: String) { messages += text }
        override fun onPhoneAction(action: PhoneAction) { actions += action }
    }

    fun testStateSaysWhatIsMissing() {
        val prefs = context.getSharedPreferences("remote-test", 0)
        prefs.edit().clear().commit()
        val remote = Remote(prefs, BindingLibrary(prefs) { Slot("C-b", listOf(BindingStep.Key(2, 1))) }, hooks)
        remote.connect()
        assertEquals(Link.NOT_SET_UP, remote.state.link)
        prefs.edit().putString("host", "192.0.2.1").putString("computer_name", "desk").putString("input_token", "a".repeat(32)).commit()
        assertEquals(LinkState(Link.NO_PIN, "desk", remote.state.text), remote.state)
        prefs.edit().putString("server_pin", "b".repeat(64)).commit()
        assertEquals(Link.OFF, remote.state.link)
        assertFalse(remote.linked)
        prefs.edit().clear().commit()
    }

    fun testNothingIsQueuedOrArmedWithoutAConnection() {
        val prefs = context.getSharedPreferences("remote-test", 0)
        prefs.edit().clear().commit()
        val remote = Remote(prefs, BindingLibrary(prefs) { Slot("C-b", listOf(BindingStep.Key(2, 1))) }, hooks)
        val key = Slot("a", listOf(BindingStep.Key(1)))
        assertFalse(remote.press(key))
        assertFalse(remote.fire(Slot("Ctrl", listOf(BindingStep.Modifier(1)))))
        assertFalse(remote.type("a"))
        assertEquals(0, remote.modifiers)
        // The reason is given once, not for every touch.
        assertEquals(1, messages.size)
        // What only concerns the phone still works, but not while the layout is being edited.
        val open = Slot("Voice", listOf(BindingStep.Local.VOICE))
        assertTrue(remote.fire(open))
        remote.editing = true
        assertFalse(remote.fire(open))
        assertEquals(listOf(PhoneAction.OPEN_VOICE), actions)
        prefs.edit().clear().commit()
    }

    fun testFailuresReadAsOneLineWithoutTheOldMenu() {
        for (status in listOf(2, 5, 7, 9)) {
            val text = Remote.words(inputFailure(InputRejected(status)))
            assertFalse(text, text.contains('\n') || text.contains('≡'))
        }
        assertEquals("PC rejected input · see More", Remote.words(inputFailure(InputRejected(2))))
    }
}
