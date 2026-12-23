package dev.shayna.sensorportal

/**
 * Line format: {"t":<phone epoch ms>,"ts":<event ns>,"type":"...","v":[...],"acc":N}
 * with an optional trailing "x" holding extra raw JSON (identity strings, metadata).
 */
object Wire {
    private val builders = ThreadLocal.withInitial { StringBuilder(256) }

    private fun num(sb: StringBuilder, f: Float) {
        if (f.isNaN() || f.isInfinite()) sb.append("null") else sb.append(f)
    }

    private fun num(sb: StringBuilder, d: Double) {
        if (d.isNaN() || d.isInfinite()) sb.append("null") else sb.append(d)
    }

    private fun head(sb: StringBuilder, type: String, ts: Long) {
        sb.setLength(0)
        sb.append("{\"t\":").append(System.currentTimeMillis())
            .append(",\"ts\":").append(ts)
            .append(",\"type\":").append(quote(type))
            .append(",\"v\":[")
    }

    private fun tail(sb: StringBuilder, acc: Int, x: String?): ByteArray {
        sb.append("],\"acc\":").append(acc)
        if (x != null) sb.append(",\"x\":").append(x)
        sb.append("}\n")
        return sb.toString().toByteArray(Charsets.UTF_8)
    }

    fun sensor(type: String, ts: Long, values: FloatArray, acc: Int): ByteArray {
        val sb = builders.get()!!
        head(sb, type, ts)
        for (i in values.indices) {
            if (i > 0) sb.append(',')
            num(sb, values[i])
        }
        return tail(sb, acc, null)
    }

    fun generic(type: String, ts: Long, values: DoubleArray, acc: Int, x: String?): ByteArray {
        val sb = builders.get()!!
        head(sb, type, ts)
        for (i in values.indices) {
            if (i > 0) sb.append(',')
            num(sb, values[i])
        }
        return tail(sb, acc, x)
    }

    fun quote(s: String?): String {
        if (s == null) return "null"
        val sb = StringBuilder(s.length + 2).append('"')
        for (c in s) {
            when {
                c == '"' -> sb.append("\\\"")
                c == '\\' -> sb.append("\\\\")
                c == '\n' -> sb.append("\\n")
                c == '\r' -> sb.append("\\r")
                c == '\t' -> sb.append("\\t")
                c < ' ' -> sb.append(String.format("\\u%04x", c.code))
                else -> sb.append(c)
            }
        }
        return sb.append('"').toString()
    }
}
