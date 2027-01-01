package org.libreomi.app.platform

import java.nio.ByteBuffer
import java.nio.ByteOrder
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AudioImportTest {
    @Test
    fun wavHeaderFollows16kMonoPcm16Layout() {
        val header = buildPcm16WavHeader(dataLen = 32_000)
        assertEquals(44, header.size)
        val buf = ByteBuffer.wrap(header).order(ByteOrder.LITTLE_ENDIAN)
        assertEquals("RIFF", String(header, 0, 4, Charsets.US_ASCII))
        assertEquals(32_036, buf.getInt(4))
        assertEquals("WAVE", String(header, 8, 4, Charsets.US_ASCII))
        assertEquals("fmt ", String(header, 12, 4, Charsets.US_ASCII))
        assertEquals(16, buf.getInt(16))
        assertEquals(1.toShort(), buf.getShort(20)) // PCM
        assertEquals(1.toShort(), buf.getShort(22)) // mono
        assertEquals(16_000, buf.getInt(24))
        assertEquals(32_000, buf.getInt(28)) // byte rate
        assertEquals(2.toShort(), buf.getShort(32)) // block align
        assertEquals(16.toShort(), buf.getShort(34)) // bits per sample
        assertEquals("data", String(header, 36, 4, Charsets.US_ASCII))
        assertEquals(32_000, buf.getInt(40))

        // 음수 길이는 0으로 고정한다.
        val clamped = ByteBuffer.wrap(buildPcm16WavHeader(dataLen = -10)).order(ByteOrder.LITTLE_ENDIAN)
        assertEquals(36, clamped.getInt(4))
        assertEquals(0, clamped.getInt(40))
    }

    @Test
    fun mimeAndExtensionGuardsAcceptAudioAndRejectVideo() {
        assertTrue(isSupportedAudioMime("audio/mpeg"))
        assertTrue(isSupportedAudioMime("audio/mp4"))
        assertTrue(isSupportedAudioMime("audio/flac"))
        assertTrue(isSupportedAudioMime("application/ogg"))
        assertTrue(isSupportedAudioMime("application/octet-stream"))
        assertTrue(isSupportedAudioMime(null))
        assertFalse(isSupportedAudioMime("video/mp4"))
        assertFalse(isSupportedAudioMime("image/png"))
        assertFalse(isSupportedAudioMime("text/plain"))

        for (ext in listOf("wav", ".M4A", "mp3", "aac", "flac", "ogg", "opus")) {
            assertTrue(ext, isSupportedAudioExtension(ext))
        }
        assertFalse(isSupportedAudioExtension("mp4"))
        assertFalse(isSupportedAudioExtension("mkv"))
        assertFalse(isSupportedAudioExtension("pdf"))
    }

    @Test
    fun stereo16BitDownmixesToMonoWithoutClip() {
        val frames = 4
        val input = ByteBuffer.allocate(frames * 2 * 2).order(ByteOrder.LITTLE_ENDIAN)
        val pairs = listOf(
            16_000.toShort() to (-16_000).toShort(), // 평균 0
            20_000.toShort() to 10_000.toShort(), // 평균 15_000
            (-20_000).toShort() to (-10_000).toShort(), // 평균 -15_000
            Short.MAX_VALUE to Short.MAX_VALUE,
        )
        for ((l, r) in pairs) {
            input.putShort(l)
            input.putShort(r)
        }
        val resampler = PcmResampler(sampleRate = 16_000, channels = 2, encoding = PcmEncoding.PCM_16)
        val out = ByteBuffer.wrap(resampler.process(input.array())).order(ByteOrder.LITTLE_ENDIAN)
        assertEquals(frames * 2, out.remaining())
        assertEquals(0, out.getShort(0).toInt())
        assertTrue(kotlin.math.abs(out.getShort(2).toInt() - 15_000) <= 2)
        assertTrue(kotlin.math.abs(out.getShort(4).toInt() - (-15_000)) <= 2)
        assertTrue(out.getShort(6) >= 32_760)
    }

    @Test
    fun resamplerDownsamples48kAndPreservesStateAcrossChunks() {
        val totalInputFrames = 480 // 10ms @ 48 kHz -> 160 samples @ 16 kHz
        val raw = ByteBuffer.allocate(totalInputFrames * 2).order(ByteOrder.LITTLE_ENDIAN)
        for (i in 0 until totalInputFrames) {
            raw.putShort(10_000.toShort())
        }
        val bytes = raw.array()

        val single = PcmResampler(48_000, 1, PcmEncoding.PCM_16).process(bytes)
        val chunkedResampler = PcmResampler(48_000, 1, PcmEncoding.PCM_16)
        val part1 = chunkedResampler.process(bytes, 240)
        val part2 = chunkedResampler.process(bytes.copyOfRange(240, bytes.size))
        val combined = part1 + part2

        assertEquals(single.size, combined.size)
        assertTrue(single.size in 316..324) // ~160 samples * 2 bytes
        assertArrayEquals(single, combined)
    }

    @Test
    fun floatAnd8BitEncodingsConvertAndClamp() {
        val floatBuf = ByteBuffer.allocate(16).order(ByteOrder.LITTLE_ENDIAN)
        floatBuf.putFloat(0f).putFloat(2.0f).putFloat(-2.0f).putFloat(0.5f)
        val fromFloat = ByteBuffer.wrap(
            PcmResampler(16_000, 1, PcmEncoding.PCM_FLOAT).process(floatBuf.array()),
        ).order(ByteOrder.LITTLE_ENDIAN)
        assertEquals(0, fromFloat.getShort(0).toInt())
        assertEquals(32_767, fromFloat.getShort(2).toInt())
        assertEquals(-32_767, fromFloat.getShort(4).toInt())
        assertTrue(kotlin.math.abs(fromFloat.getShort(6).toInt() - 16_383) <= 2)

        val pcm8 = byteArrayOf(128.toByte(), 255.toByte(), 0.toByte())
        val from8 = ByteBuffer.wrap(
            PcmResampler(16_000, 1, PcmEncoding.PCM_8).process(pcm8),
        ).order(ByteOrder.LITTLE_ENDIAN)
        assertEquals(0, from8.getShort(0).toInt())
        assertTrue(from8.getShort(2) > 32_000)
        assertTrue(from8.getShort(4) <= -32_760)
    }

    @Test
    fun incompleteTrailingFrameIsIgnored() {
        val resampler = PcmResampler(16_000, 2, PcmEncoding.PCM_16)
        assertEquals(0, resampler.process(byteArrayOf(1, 2, 3)).size)
        assertEquals(0, resampler.process(ByteArray(0)).size)
    }
}
