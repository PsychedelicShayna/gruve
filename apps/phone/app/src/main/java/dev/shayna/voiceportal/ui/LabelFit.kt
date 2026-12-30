package dev.shayna.voiceportal.ui

/** A label as it is drawn: one or two lines at one text size. */
data class FittedLabel(val lines: List<String>, val size: Float)

/**
 * Makes a label fit its key. It first gets a little smaller, then breaks at a space, then gets as
 * small as [smallest], and only then loses its end. [measure] gives the width at the [largest] size.
 */
fun fitLabel(label: String, width: Float, largest: Float, smallest: Float, measure: (String) -> Float): FittedLabel {
    val whole = measure(label)
    if (whole <= width || label.isEmpty()) return FittedLabel(listOf(label), largest)
    val room = width.coerceAtLeast(0f)
    val single = largest * room / whole
    if (single >= largest * STILL_LARGE) return FittedLabel(listOf(label), single)
    val broken = label.indices.filter { label[it] == ' ' }
        .map { listOf(label.substring(0, it).trim(), label.substring(it).trim()) }
        .filter { lines -> lines.none(String::isEmpty) }
        .minByOrNull { lines -> lines.maxOf(measure) }
    if (broken != null) {
        val size = minOf(largest * STILL_LARGE, largest * room / broken.maxOf(measure))
        if (size > single && size >= smallest) return FittedLabel(broken, size)
    }
    if (single >= smallest) return FittedLabel(listOf(label), single)
    val fits = label.indices.reversed().firstOrNull { measure(label.substring(0, it) + "…") * smallest / largest <= room } ?: 0
    return FittedLabel(listOf(label.substring(0, fits).trimEnd() + "…"), smallest)
}

/** Down to this share of its size a label still reads as large. Two lines are never larger. */
private const val STILL_LARGE = .82f
