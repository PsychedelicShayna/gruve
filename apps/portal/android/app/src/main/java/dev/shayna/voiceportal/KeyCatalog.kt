package dev.shayna.voiceportal

/** Append-only VPCT key IDs. Keep the daemon catalog in inputkeys.go in the same order. */
object KeyCatalog {
    data class Key(val id: Int, val label: String, val keysym: String, val group: String)

    val keys: List<Key> = listOf(
        Key(1, "A", "a", "Letters"),
        Key(2, "B", "b", "Letters"),
        Key(3, "C", "c", "Letters"),
        Key(4, "D", "d", "Letters"),
        Key(5, "E", "e", "Letters"),
        Key(6, "F", "f", "Letters"),
        Key(7, "G", "g", "Letters"),
        Key(8, "H", "h", "Letters"),
        Key(9, "I", "i", "Letters"),
        Key(10, "J", "j", "Letters"),
        Key(11, "K", "k", "Letters"),
        Key(12, "L", "l", "Letters"),
        Key(13, "M", "m", "Letters"),
        Key(14, "N", "n", "Letters"),
        Key(15, "O", "o", "Letters"),
        Key(16, "P", "p", "Letters"),
        Key(17, "Q", "q", "Letters"),
        Key(18, "R", "r", "Letters"),
        Key(19, "S", "s", "Letters"),
        Key(20, "T", "t", "Letters"),
        Key(21, "U", "u", "Letters"),
        Key(22, "V", "v", "Letters"),
        Key(23, "W", "w", "Letters"),
        Key(24, "X", "x", "Letters"),
        Key(25, "Y", "y", "Letters"),
        Key(26, "Z", "z", "Letters"),
        Key(27, "0", "0", "Digits"),
        Key(28, "1", "1", "Digits"),
        Key(29, "2", "2", "Digits"),
        Key(30, "3", "3", "Digits"),
        Key(31, "4", "4", "Digits"),
        Key(32, "5", "5", "Digits"),
        Key(33, "6", "6", "Digits"),
        Key(34, "7", "7", "Digits"),
        Key(35, "8", "8", "Digits"),
        Key(36, "9", "9", "Digits"),
        Key(37, "F1", "F1", "Function"),
        Key(38, "F2", "F2", "Function"),
        Key(39, "F3", "F3", "Function"),
        Key(40, "F4", "F4", "Function"),
        Key(41, "F5", "F5", "Function"),
        Key(42, "F6", "F6", "Function"),
        Key(43, "F7", "F7", "Function"),
        Key(44, "F8", "F8", "Function"),
        Key(45, "F9", "F9", "Function"),
        Key(46, "F10", "F10", "Function"),
        Key(47, "F11", "F11", "Function"),
        Key(48, "F12", "F12", "Function"),
        Key(49, "Home", "Home", "Navigation / editing"),
        Key(50, "End", "End", "Navigation / editing"),
        Key(51, "Left", "Left", "Navigation / editing"),
        Key(52, "Right", "Right", "Navigation / editing"),
        Key(53, "Up", "Up", "Navigation / editing"),
        Key(54, "Down", "Down", "Navigation / editing"),
        Key(55, "Page Up", "Prior", "Navigation / editing"),
        Key(56, "Page Down", "Next", "Navigation / editing"),
        Key(57, "Insert", "Insert", "Navigation / editing"),
        Key(58, "Delete", "Delete", "Navigation / editing"),
        Key(59, "Backspace", "BackSpace", "Navigation / editing"),
        Key(60, "Space", "space", "Navigation / editing"),
        Key(61, "Tab", "Tab", "Navigation / editing"),
        Key(62, "Enter", "Return", "Navigation / editing"),
        Key(63, "Escape", "Escape", "Navigation / editing"),
        Key(64, "Menu", "Menu", "Navigation / editing"),
        Key(65, ";", "semicolon", "Punctuation"),
        Key(66, ":", "colon", "Punctuation"),
        Key(67, "-", "minus", "Punctuation"),
        Key(68, ".", "period", "Punctuation"),
        Key(69, "/", "slash", "Punctuation"),
        Key(70, "|", "bar", "Punctuation"),
        Key(71, "[", "bracketleft", "Punctuation"),
        Key(72, "]", "bracketright", "Punctuation"),
        Key(73, "{", "braceleft", "Punctuation"),
        Key(74, "}", "braceright", "Punctuation"),
        Key(75, "(", "parenleft", "Punctuation"),
        Key(76, ")", "parenright", "Punctuation"),
        Key(77, "\\", "backslash", "Punctuation"),
        Key(78, "'", "apostrophe", "Punctuation"),
        Key(79, "\"", "quotedbl", "Punctuation"),
        Key(80, "`", "grave", "Punctuation"),
        Key(81, "~", "asciitilde", "Punctuation"),
        Key(82, "_", "underscore", "Punctuation"),
        Key(83, "=", "equal", "Punctuation"),
        Key(84, "+", "plus", "Punctuation"),
        Key(85, ",", "comma", "Punctuation"),
        Key(86, "<", "less", "Punctuation"),
        Key(87, ">", "greater", "Punctuation"),
        Key(88, "?", "question", "Punctuation"),
        Key(89, "!", "exclam", "Punctuation"),
        Key(90, "@", "at", "Punctuation"),
        Key(91, "#", "numbersign", "Punctuation"),
        Key(92, "\$", "dollar", "Punctuation"),
        Key(93, "%", "percent", "Punctuation"),
        Key(94, "^", "asciicircum", "Punctuation"),
        Key(95, "&", "ampersand", "Punctuation"),
        Key(96, "*", "asterisk", "Punctuation"),
        Key(97, "F13", "F13", "Function"),
        Key(98, "F14", "F14", "Function"),
        Key(99, "F15", "F15", "Function"),
        Key(100, "F16", "F16", "Function"),
        Key(101, "F17", "F17", "Function"),
        Key(102, "F18", "F18", "Function"),
        Key(103, "F19", "F19", "Function"),
        Key(104, "F20", "F20", "Function"),
        Key(105, "F21", "F21", "Function"),
        Key(106, "F22", "F22", "Function"),
        Key(107, "F23", "F23", "Function"),
        Key(108, "F24", "F24", "Function"),
        Key(109, "Left Ctrl", "Control_L", "Physical modifiers"),
        Key(110, "Right Ctrl", "Control_R", "Physical modifiers"),
        Key(111, "Left Alt", "Alt_L", "Physical modifiers"),
        Key(112, "Right Alt", "Alt_R", "Physical modifiers"),
        Key(113, "Left Shift", "Shift_L", "Physical modifiers"),
        Key(114, "Right Shift", "Shift_R", "Physical modifiers"),
        Key(115, "Left Super", "Super_L", "Physical modifiers"),
        Key(116, "Right Super", "Super_R", "Physical modifiers"),
        Key(117, "AltGr", "ISO_Level3_Shift", "Physical modifiers"),
        Key(118, "Compose", "Multi_key", "Physical modifiers"),
        Key(119, "Caps Lock", "Caps_Lock", "Locks / system"),
        Key(120, "Num Lock", "Num_Lock", "Locks / system"),
        Key(121, "Scroll Lock", "Scroll_Lock", "Locks / system"),
        Key(122, "Print Screen", "Print", "Locks / system"),
        Key(123, "SysRq", "Sys_Req", "Locks / system"),
        Key(124, "Pause", "Pause", "Locks / system"),
        Key(125, "Break", "Break", "Locks / system"),
        Key(126, "Numpad 0", "KP_0", "Numpad"),
        Key(127, "Numpad 1", "KP_1", "Numpad"),
        Key(128, "Numpad 2", "KP_2", "Numpad"),
        Key(129, "Numpad 3", "KP_3", "Numpad"),
        Key(130, "Numpad 4", "KP_4", "Numpad"),
        Key(131, "Numpad 5", "KP_5", "Numpad"),
        Key(132, "Numpad 6", "KP_6", "Numpad"),
        Key(133, "Numpad 7", "KP_7", "Numpad"),
        Key(134, "Numpad 8", "KP_8", "Numpad"),
        Key(135, "Numpad 9", "KP_9", "Numpad"),
        Key(136, "Numpad +", "KP_Add", "Numpad"),
        Key(137, "Numpad -", "KP_Subtract", "Numpad"),
        Key(138, "Numpad *", "KP_Multiply", "Numpad"),
        Key(139, "Numpad /", "KP_Divide", "Numpad"),
        Key(140, "Numpad .", "KP_Decimal", "Numpad"),
        Key(141, "Numpad Enter", "KP_Enter", "Numpad"),
        Key(142, "Numpad =", "KP_Equal", "Numpad"),
        Key(143, "Numpad separator", "KP_Separator", "Numpad"),
        Key(144, "Numpad Home", "KP_Home", "Numpad"),
        Key(145, "Numpad End", "KP_End", "Numpad"),
        Key(146, "Numpad Left", "KP_Left", "Numpad"),
        Key(147, "Numpad Right", "KP_Right", "Numpad"),
        Key(148, "Numpad Up", "KP_Up", "Numpad"),
        Key(149, "Numpad Down", "KP_Down", "Numpad"),
        Key(150, "Numpad Page Up", "KP_Prior", "Numpad"),
        Key(151, "Numpad Page Down", "KP_Next", "Numpad"),
        Key(152, "Numpad Insert", "KP_Insert", "Numpad"),
        Key(153, "Numpad Delete", "KP_Delete", "Numpad"),
        Key(154, "Numpad Begin", "KP_Begin", "Numpad"),
        Key(155, "Mute", "XF86AudioMute", "Media / hardware"),
        Key(156, "Volume Down", "XF86AudioLowerVolume", "Media / hardware"),
        Key(157, "Volume Up", "XF86AudioRaiseVolume", "Media / hardware"),
        Key(158, "Media Play", "XF86AudioPlay", "Media / hardware"),
        Key(159, "Media Pause", "XF86AudioPause", "Media / hardware"),
        Key(160, "Media Stop", "XF86AudioStop", "Media / hardware"),
        Key(161, "Previous Track", "XF86AudioPrev", "Media / hardware"),
        Key(162, "Next Track", "XF86AudioNext", "Media / hardware"),
        Key(163, "Media Record", "XF86AudioRecord", "Media / hardware"),
        Key(164, "Media Rewind", "XF86AudioRewind", "Media / hardware"),
        Key(165, "Media Forward", "XF86AudioForward", "Media / hardware"),
        Key(166, "Microphone Mute", "XF86AudioMicMute", "Media / hardware"),
        Key(167, "Eject", "XF86Eject", "Media / hardware"),
        Key(168, "Brightness Down", "XF86MonBrightnessDown", "Media / hardware"),
        Key(169, "Brightness Up", "XF86MonBrightnessUp", "Media / hardware"),
        Key(170, "Power", "XF86PowerOff", "Media / hardware"),
        Key(171, "Sleep", "XF86Sleep", "Media / hardware"),
        Key(172, "Wake Up", "XF86WakeUp", "Media / hardware"),
        Key(173, "Browser Back", "XF86Back", "Browser / applications"),
        Key(174, "Browser Forward", "XF86Forward", "Browser / applications"),
        Key(175, "Browser Stop", "XF86Stop", "Browser / applications"),
        Key(176, "Browser Refresh", "XF86Refresh", "Browser / applications"),
        Key(177, "Browser Search", "XF86Search", "Browser / applications"),
        Key(178, "Browser Favorites", "XF86Favorites", "Browser / applications"),
        Key(179, "Browser Home", "XF86HomePage", "Browser / applications"),
        Key(180, "Web Browser", "XF86WWW", "Browser / applications"),
        Key(181, "Mail", "XF86Mail", "Browser / applications"),
        Key(182, "Calculator", "XF86Calculator", "Browser / applications"),
        Key(183, "My Computer", "XF86MyComputer", "Browser / applications"),
        Key(184, "Media Player", "XF86AudioMedia", "Browser / applications")
    )
    val maxId: Int = keys.last().id

    fun label(id: Int): String = keys.getOrNull(id - 1)?.label ?: "Key $id"

    fun chordLabel(id: Int, mods: Int): String = buildString {
        if (mods and 1 != 0) append("Ctrl+")
        if (mods and 2 != 0) append("Alt+")
        if (mods and 4 != 0) append("Shift+")
        if (mods and 8 != 0) append("Super+")
        append(label(id))
    }

    /** Dedicated punctuation IDs already carry their keysym shift; letters share A–Z IDs. */
    fun characterKey(value: Char): Pair<Int, Int>? = when (value) {
        in 'a'..'z' -> (value - 'a' + 1) to 0
        in 'A'..'Z' -> (value - 'A' + 1) to 4
        in '0'..'9' -> (value - '0' + 27) to 0
        ' ' -> 60 to 0
        '\t' -> 61 to 0
        '\r', '\n' -> 62 to 0
        ';' -> 65 to 0
        ':' -> 66 to 0
        '-' -> 67 to 0
        '.' -> 68 to 0
        '/' -> 69 to 0
        '|' -> 70 to 0
        '[' -> 71 to 0
        ']' -> 72 to 0
        '{' -> 73 to 0
        '}' -> 74 to 0
        '(' -> 75 to 0
        ')' -> 76 to 0
        '\\' -> 77 to 0
        '\'' -> 78 to 0
        '"' -> 79 to 0
        '`' -> 80 to 0
        '~' -> 81 to 0
        '_' -> 82 to 0
        '=' -> 83 to 0
        '+' -> 84 to 0
        ',' -> 85 to 0
        '<' -> 86 to 0
        '>' -> 87 to 0
        '?' -> 88 to 0
        '!' -> 89 to 0
        '@' -> 90 to 0
        '#' -> 91 to 0
        '\$' -> 92 to 0
        '%' -> 93 to 0
        '^' -> 94 to 0
        '&' -> 95 to 0
        '*' -> 96 to 0
        else -> null
    }
}
