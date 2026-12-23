import dev.shayna.voiceportal.PortalProtocol
import dev.shayna.voiceportal.KeyCatalog
import dev.shayna.voiceportal.Spectrogram
import java.io.ByteArrayInputStream
import java.io.DataInputStream
import java.io.File
import java.nio.ByteBuffer
import kotlin.math.PI
import kotlin.math.sin

fun main(args: Array<String>) {
    for (line in File(args[0]).readLines()) {
        if (line.isEmpty() || line.startsWith("#")) continue
        val f = line.split('|')
        val op = f[1].toInt()
        val body = unhex(f[3])
        val payload = if (op == PortalProtocol.KEY) {
            val key = ((body[0].toInt() and 255) shl 8) or (body[1].toInt() and 255)
            PortalProtocol.chord(key, body[2].toInt() and 255, body[3].toInt() and 255)
        } else body
        val encoded = PortalProtocol.frame(op, f[2], payload)
        check(encoded.contentEquals(unhex(f[4]))) { "Wire mismatch ${f[0]}" }
    }
    fun rejected(block: () -> Unit) { var failed=false;try{block()}catch(_:IllegalArgumentException){failed=true};check(failed) }
    rejected { PortalProtocol.frame(1,"é".repeat(17),ByteArray(8)) }
    rejected { PortalProtocol.frame(1,"",ByteArray(8)) }
    rejected { PortalProtocol.frame(17,"tok",ByteArray(3)) }
    rejected { PortalProtocol.frame(255,"tok") }
    rejected { PortalProtocol.chord(0, 0) }
    rejected { PortalProtocol.chord(KeyCatalog.maxId + 1, 0) }
    rejected { PortalProtocol.chord(1, -1) }
    rejected { PortalProtocol.chord(1, 16) }
    rejected { PortalProtocol.chord(1, 0, -1) }
    rejected { PortalProtocol.chord(1, 0, 3) }
    check(PortalProtocol.chord(69, 0).contentEquals(byteArrayOf(0, 69, 0, 0)))
    check(PortalProtocol.chord(70, 0).contentEquals(byteArrayOf(0, 70, 0, 0)))
    check(KeyCatalog.keys.map { it.id } == (1..KeyCatalog.maxId).toList())
    check(KeyCatalog.keys.map { it.keysym }.distinct().size == KeyCatalog.keys.size)
    for (action in 0..2) {
        val key = KeyCatalog.maxId
        check(PortalProtocol.chord(key, 15, action).contentEquals(byteArrayOf((key shr 8).toByte(), key.toByte(), 15, action.toByte())))
    }
    for (character in ' '..'~') {
        val (key, mods) = KeyCatalog.characterKey(character) ?: error("Missing printable key $character")
        check(key in 1..KeyCatalog.maxId && mods in 0..15)
    }
    check(KeyCatalog.characterKey('[') != KeyCatalog.characterKey('{'))
    check(KeyCatalog.characterKey('A') == (1 to 4))
    check(KeyCatalog.characterKey('\t') == (61 to 0))
    check(KeyCatalog.characterKey('\n') == (62 to 0))
    check(KeyCatalog.characterKey('é') == null)
    rejected { PortalProtocol.frame(PortalProtocol.TEXT, "tok", byteArrayOf(0)) }
    rejected { PortalProtocol.frame(PortalProtocol.TEXT, "tok", byteArrayOf(0xc0.toByte(), 0x80.toByte())) }
    rejected { PortalProtocol.text("\uD800") }
    rejected { PortalProtocol.text("x".repeat(PortalProtocol.MAX_TEXT + 1)) }
    rejected { PortalProtocol.action("") }
    rejected { PortalProtocol.action("stt;id") }
    rejected { PortalProtocol.action("a".repeat(65)) }
    check(PortalProtocol.text("café\n\t\"\$HOME\"").contentEquals("café\n\t\"\$HOME\"".toByteArray()))
    check(PortalProtocol.text("é".repeat(PortalProtocol.MAX_TEXT / 2)).size == PortalProtocol.MAX_TEXT)
    fun response(op:Int, n:Int, body:ByteArray=byteArrayOf()):DataInputStream {
        val h=ByteBuffer.allocate(12+body.size).put("VPCR".toByteArray()).put(1).put(op.toByte()).put(0).put(0).putInt(n).put(body).array()
        return DataInputStream(ByteArrayInputStream(h))
    }
    rejected { PortalProtocol.reply(response(1,16385),1) }
    rejected { PortalProtocol.reply(response(17,2,"{}".toByteArray()),1) }
    check(PortalProtocol.reply(response(1,2,"{}".toByteArray()),1).json == "{}")
    for (hz in listOf(100.0, 440.0, 4000.0, 15000.0)) {
        val spectrum=Spectrogram()
        val pcm=ByteArray(1920)
        var t=0
        repeat(Spectrogram.HOP_FRAMES) {
            for(i in 0 until 960){val n=(sin(2*PI*hz*t++/48000)*328).toInt();pcm[i*2]=n.toByte();pcm[i*2+1]=(n shr 8).toByte()}
            spectrum.offer(pcm,0)
        }
        val colors=spectrum.column() ?: error("Missing tone spectrum")
        val level=colors.map { Spectrogram.PALETTE.indexOf(it) }
        val peak=level.indices.maxBy { level[it] }
        val expected=spectrum.rows-1-Math.round(Spectrogram.fractionOf(hz)*(spectrum.rows-1)).toInt()
        check(kotlin.math.abs(peak-expected)<=2) { "$hz Hz plotted at row $peak, expected $expected" }
        check(level[peak] in 150..230) { "-40 dBFS tone at palette ${level[peak]}, expected mid-bright" }
        if (hz >= 1000) check(level.count { it>level[peak]/2 }<12) { "$hz Hz smeared over ${level.count { it>level[peak]/2 }} rows" }
        check(spectrum.column()==null) { "Replayed stale capture as new history" }
    }
    val silent=Spectrogram().apply { repeat(Spectrogram.HOP_FRAMES) { offer(ByteArray(1920),0) } }.column() ?: error("Missing silent column")
    check(silent.all { it==Spectrogram.PALETTE[0] }) { "Silence must stay black" }
    println("Portal shared vectors, reply bounds, UTF-8 tokens, and spectrogram tone rows passed")
}
