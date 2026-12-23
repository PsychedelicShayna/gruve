import dev.shayna.voiceportal.ClipboardFrame
import java.io.File
import kotlin.system.exitProcess

// Plain-kotlinc clipboard frame vectors and bounds; transport is covered by SecureTransportTest.

var failures = 0
var checks = 0

fun check(cond: Boolean, what: String) {
    checks++
    if (!cond) {
        failures++
        System.err.println("FAIL: $what")
    }
}

fun hex(b: ByteArray) = b.joinToString("") { "%02x".format(it) }
fun unhex(s: String) = ByteArray(s.length / 2) { s.substring(it * 2, it * 2 + 2).toInt(16).toByte() }

fun throwsIae(f: () -> Unit): Boolean = try { f(); false } catch (e: IllegalArgumentException) { true }

fun main(args: Array<String>) {
    // Vectors shared with the daemon's Go test: both sides must produce these exact bytes.
    var vectors = 0
    for (line in File(args[0]).readLines()) {
        if (line.isEmpty() || line.startsWith("#")) continue
        val f = line.split("|")
        check(f.size == 5, "vector line has 5 fields: $line")
        val text = String(unhex(f[3]), Charsets.UTF_8)
        val got = ClipboardFrame.encode(f[1].toInt(), f[2], text)
        check(hex(got) == f[4], "vector ${f[0]}: got ${hex(got)}")
        vectors++
    }
    check(vectors >= 5, "read $vectors vectors")

    // Rejections happen before anything is sent.
    check(throwsIae { ClipboardFrame.encode(7, "", "x") }, "method out of range")
    check(throwsIae { ClipboardFrame.encode(-1, "", "x") }, "negative method")
    check(throwsIae { ClipboardFrame.encode(1, "x".repeat(33), "x") }, "token 33 bytes")
    check(throwsIae { ClipboardFrame.encode(1, "é".repeat(17), "x") }, "token 34 UTF-8 bytes")
    check(throwsIae { ClipboardFrame.encode(1, "", "a\u0000b") }, "NUL in text")
    check(throwsIae { ClipboardFrame.encode(1, "", "x".repeat(ClipboardFrame.MAX_TEXT + 1)) }, "text over limit")
    check(ClipboardFrame.encode(1, "x".repeat(32), "x".repeat(ClipboardFrame.MAX_TEXT)).size == 44 + ClipboardFrame.MAX_TEXT, "limits are inclusive")
    // Length counts UTF-8 bytes, not chars: 😀 is 2 chars and 4 bytes.
    val emoji = ClipboardFrame.encode(1, "", "😀")
    check(emoji.size == 44 + 4 && emoji[11].toInt() == 4, "length is in bytes")
    // A lone surrogate cannot be valid UTF-8; Java substitutes '?', so the daemon never sees invalid bytes.
    val lone = ClipboardFrame.encode(1, "", "a\uD800b")
    check(String(lone, 44, lone.size - 44, Charsets.UTF_8) == "a?b", "lone surrogate becomes ?")

    check(ClipboardFrame.METHODS.size == 7, "seven wire methods")
    check((0..7).all { ClipboardFrame.statusText(it).isNotBlank() }, "every status has text")
    check(ClipboardFrame.clipboardSet(0) && ClipboardFrame.clipboardSet(6) && !ClipboardFrame.clipboardSet(5), "clipboardSet")


    println("$checks checks, $failures failures")
    exitProcess(if (failures == 0) 0 else 1)
}
