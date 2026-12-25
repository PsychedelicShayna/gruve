package dev.shayna.voiceportal

/** Preserve selection order and existing receiver slots. Only the promoted source moves. */
internal fun routes(selected: List<Int>, old: Map<Int, Int> = emptyMap()): Map<Int, Int> {
    require(selected.isNotEmpty() && selected.distinct() == selected && selected.all { it in 0..4 })
    val slots = mutableMapOf(selected.first() to 0)
    for (id in selected.drop(1)) old[id]?.takeIf { it in 1..4 }?.let { slots[id] = it }
    for (id in selected.drop(1)) if (id !in slots) {
        slots[id] = if (id != 0 && id !in slots.values) id else (1..4).first { it !in slots.values }
    }
    return selected.associateWith { slots.getValue(it) }
}

internal fun selectedSources(prefs: android.content.SharedPreferences): List<Int> {
    val ids = prefs.getString("sources_v2", null)?.split(",")?.mapNotNull { it.toIntOrNull() }
        ?.filter { it in 0..4 }?.distinct()
    if (!ids.isNullOrEmpty()) return ids
    val legacy = prefs.getInt("source_choice", 0) - 1
    return if (legacy in 0..4) listOf(legacy) else (0..4).toList()
}
