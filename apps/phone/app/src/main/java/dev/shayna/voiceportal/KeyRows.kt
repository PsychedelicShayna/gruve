package dev.shayna.voiceportal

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
