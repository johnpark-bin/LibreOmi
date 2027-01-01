package org.libreomi.app.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.weft.Conversation
import uniffi.weft.RetainedAudioAnchor
import uniffi.weft.RetainedAudioInfo
import uniffi.weft.Segment
import uniffi.weft.Source

class AudioPlaybackTest {
    private fun seg(startAt: Long, endAt: Long, startSec: Double = 0.0, text: String = "말") = Segment(
        text = text,
        speakerId = 0L,
        start = startSec,
        end = startSec + (endAt - startAt) / 1000.0,
        isUser = false,
        startAt = startAt,
        endAt = endAt,
        rawText = null,
        userEdited = false,
    )

    private fun conv(createdAt: Long, segments: List<Segment>) = Conversation(
        id = "c1",
        createdAt = createdAt,
        title = "",
        summary = "",
        segments = segments,
        source = Source.PHONE_MIC,
        sttBackend = null,
        llmBackend = null,
        topics = emptyList(),
        fragment = false,
        speakerNames = emptyMap(),
    )

    @Test
    fun resolveAudioDurationPrefersActualWavDurationThenSamplesThenFallback() {
        val withWav = RetainedAudioInfo(
            path = "/tmp/a.wav",
            durationMs = 15_400L,
            startedAtMs = 1_000L,
            anchors = emptyList(),
            totalSamples = 160_000uL,
        )
        assertEquals(15_400L, resolveAudioDurationMs(withWav, 5_000L))

        val withSamplesOnly = withWav.copy(durationMs = null, totalSamples = 16_000uL * 8uL)
        assertEquals(8_000L, resolveAudioDurationMs(withSamplesOnly, 5_000L))

        val empty = withWav.copy(durationMs = null, totalSamples = 0uL)
        assertEquals(5_000L, resolveAudioDurationMs(empty, 5_000L))
        assertEquals(0L, resolveAudioDurationMs(null, -100L))
    }

    @Test
    fun resolveAnchorStreamMsHandlesLeadingSilencePauseGapAndClamping() {
        val info = RetainedAudioInfo(
            path = "/tmp/a.wav",
            durationMs = 12_000L,
            startedAtMs = 10_000L,
            anchors = listOf(
                RetainedAudioAnchor(streamMs = 0L, wallMs = 10_000L),
                RetainedAudioAnchor(streamMs = 6_000L, wallMs = 25_000L),
            ),
            totalSamples = 16_000uL * 12uL,
        )
        // 선행 무음 4초 뒤 첫 발화가 14_000ms에 시작되면 원음 재생 위치는 4_000ms여야 한다.
        assertEquals(4_000L, resolveAnchorStreamMs(14_000L, info, fallbackStartMs = 14_000L))
        // 앵커 이전 시각은 0ms로 고정한다.
        assertEquals(0L, resolveAnchorStreamMs(9_000L, info, fallbackStartMs = 14_000L))
        // 일시중지 공백(16_000..25_000) 내부 시각은 다음 앵커(6_000ms)로 고정한다.
        assertEquals(6_000L, resolveAnchorStreamMs(20_000L, info, fallbackStartMs = 14_000L))
        // 재개 이후 시각은 두 번째 앵커에서 진행한다.
        assertEquals(8_500L, resolveAnchorStreamMs(27_500L, info, fallbackStartMs = 14_000L))
        // 파일 길이를 넘으면 durationMs로 클램핑한다.
        assertEquals(12_000L, resolveAnchorStreamMs(99_000L, info, fallbackStartMs = 14_000L))
        // 앵커가 없으면 fallbackStartMs 기준 상대 오프셋을 사용한다.
        assertEquals(3_000L, resolveAnchorStreamMs(17_000L, null, fallbackStartMs = 14_000L))
    }

    @Test
    fun planFullAudioPlaybackSkipsLongLeadingSilenceOnlyWhenThresholdMet() {
        val longSilenceInfo = RetainedAudioInfo(
            path = "/tmp/a.wav",
            durationMs = 20_000L,
            startedAtMs = 10_000L,
            anchors = listOf(RetainedAudioAnchor(streamMs = 0L, wallMs = 10_000L)),
            totalSamples = 16_000uL * 20uL,
        )
        val cLong = conv(createdAt = 15_000L, segments = listOf(seg(15_000L, 17_000L)))
        val planSkip = planFullAudioPlayback(longSilenceInfo, cLong)
        assertTrue(planSkip.skippedLeadingSilence)
        assertEquals(5_000L, planSkip.seekMs)
        assertEquals(5_000L, planSkip.firstSpeechMs)

        val planFromStart = planFullAudioPlayback(longSilenceInfo, cLong, skipLeadingSilence = false)
        assertFalse(planFromStart.skippedLeadingSilence)
        assertEquals(0L, planFromStart.seekMs)

        val cShort = conv(createdAt = 12_000L, segments = listOf(seg(12_000L, 14_000L)))
        val planShort = planFullAudioPlayback(longSilenceInfo, cShort)
        assertFalse(planShort.skippedLeadingSilence)
        assertEquals(0L, planShort.seekMs)
        assertEquals(2_000L, planShort.firstSpeechMs)
    }

    @Test
    fun pcmPeakAmplitudeDetectsSilenceAndSignedPeaks() {
        assertEquals(0, pcmPeakAmplitude(ByteArray(320)))
        val sampleBytes = byteArrayOf(
            0x00, 0x00,
            0xFF.toByte(), 0x7F, // +32767
        )
        assertEquals(32_767, pcmPeakAmplitude(sampleBytes))
        val negBytes = byteArrayOf(0x00, 0x80.toByte()) // -32768
        assertEquals(32_768, pcmPeakAmplitude(negBytes))
        // 홀수 길이는 마지막 바이트를 안전하게 무시한다.
        assertEquals(0, pcmPeakAmplitude(byteArrayOf(0x00, 0x00, 0x7F), length = 3))
    }
}
