package dev.shayna.voiceportal.ui

import android.test.AndroidTestCase
import dev.shayna.voiceportal.KeyCatalog
import dev.shayna.voiceportal.KeyRows

/** The keyboards of the key picker, without the views. */
class KeyPickerTest : AndroidTestCase() {
    private val ids = KeyCatalog.keys.map { it.id }

    fun testEveryKeyIsReachableInExactlyOneSection() {
        assertEquals(184, ids.size)
        val placed = KeyRows.sections.values.flatten().flatten()
        assertEquals(ids, placed.sorted())
        for ((name, rows) in KeyRows.sections) {
            assertEquals(rows.flatten(), KeyRows.places(rows).map { it.id })
            for (id in rows.flatten()) assertEquals(name, KeyRows.sectionOf(id))
        }
    }

    fun testMainBlockHasTheShapeOfAUsKeyboard() {
        val places = KeyRows.places(KeyRows.sections.getValue("Main")).associateBy { it.id }
        fun key(char: Char) = places.getValue(KeyCatalog.characterKey(char)!!.first)
        // Digits, QWERTY and ASDF end together, and each row starts a little further in than the one above.
        for (last in listOf(59, 77, 62)) assertEquals(15f, places.getValue(last).run { x + width })
        assertEquals(listOf(1f, 1.5f, 1.75f, 2.25f), "1qaz".map { key(it).x })
        assertEquals(listOf(0f, 1f, 2f, 3f), "1qaz".map { key(it).y })
        // A symbol lies in the column of the key that types it with Shift.
        for ((plain, shifted) in "`1234567890".zip("~!@#$%^&*()")) assertEquals(key(plain).x, key(shifted).x)
    }

    fun testKeypadHalvesLieAlike() {
        val places = KeyRows.places(KeyRows.sections.getValue("Keypad")).associateBy { it.id }
        // 7 to Home, 8 to Up and so on: always the same distance, and named alike.
        val pairs = mapOf(133 to 144, 134 to 148, 135 to 150, 130 to 146, 131 to 154, 132 to 147, 127 to 145, 128 to 149, 129 to 151, 126 to 152, 140 to 153)
        for ((digit, move) in pairs) {
            assertEquals(4.25f, places.getValue(move).x - places.getValue(digit).x)
            assertEquals(places.getValue(digit).y, places.getValue(move).y)
            assertEquals(KeyRows.legend(move), KeyRows.small(digit))
        }
        assertEquals("Numpad 8, or Up without Num Lock", KeyRows.name(134))
    }

    fun testKeysAreLargeEnoughAndDoNotOverlap() {
        for (available in listOf(300f, 340f, 364f, 391f, 620f)) for ((name, rows) in KeyRows.sections) {
            val layout = KeyPickerLayout(rows, available)
            for (cell in layout.cells) {
                assertTrue("$name $cell", cell.right - cell.left >= Theme.TOUCH && cell.bottom - cell.top >= Theme.TOUCH)
                assertTrue("$name $cell", cell.left >= 0 && cell.right <= layout.width + .01f && cell.bottom <= layout.height + .01f)
            }
            layout.cells.forEachIndexed { i, a -> for (b in layout.cells.drop(i + 1)) {
                val apart = a.right <= b.left + .01f || b.right <= a.left + .01f || a.bottom <= b.top + .01f || b.bottom <= a.top + .01f
                assertTrue("$name: ${KeyRows.name(a.id)} covers ${KeyRows.name(b.id)}", apart)
            } }
        }
        // Only the main block has to scroll on a phone, and it takes two screens.
        assertEquals(setOf("Main"), KeyRows.sections.filterValues { KeyPickerLayout(it, 364f).width > 364f }.keys)
        assertEquals(720f, KeyPickerLayout(KeyRows.sections.getValue("Main"), 364f).width)
    }

    fun testKeysHaveNames() {
        for (id in ids) {
            assertTrue(KeyRows.legend(id).isNotBlank())
            assertTrue(KeyRows.name(id).isNotBlank())
        }
        assertEquals("comma", KeyRows.small(85))
        assertEquals("apostrophe", KeyRows.small(78))
        // Every punctuation key says what it is.
        for (id in 65..96) assertTrue(KeyRows.small(id).length in 2..10)
        assertEquals(32, (65..96).map(KeyRows::name).toSet().size)
        // A label has to make sense without the section around it.
        assertEquals(ids.size, ids.map(KeyRows::short).toSet().size)
        assertEquals("Ctrl+Shift+T", KeyRows.chord(20, 5))
        assertEquals("Super+KP 8", KeyRows.chord(134, 8))
    }
}
