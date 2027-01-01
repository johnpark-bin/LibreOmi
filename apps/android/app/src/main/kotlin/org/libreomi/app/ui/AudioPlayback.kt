package org.libreomi.app.ui

import kotlin.math.abs
import uniffi.weft.Conversation
import uniffi.weft.RetainedAudioInfo

internal const val AUDIO_SAMPLE_RATE = 16_000L
internal const val LONG_LEADING_SILENCE_MS = 3_000L

/** 전체 재생 시작 시의 시크 계획(선행 무음이 길면 첫 발화 위치로 바로 이동). */
internal data class FullPlayPlan(
    val seekMs: Long,
    val skippedLeadingSilence: Boolean,
    val firstSpeechMs: Long,
)

/**
 * 보존 원음 정보에서 표시할 실제 재생 길이(ms)를 계산한다.
 * WAV 헤더 길이(`durationMs`) → 앵커 샘플 수 → 대화 발화 길이 순으로 사용한다.
 */
internal fun resolveAudioDurationMs(info: RetainedAudioInfo?, fallbackDurationMs: Long): Long {
    info?.durationMs?.takeIf { it > 0L }?.let { return it }
    val samples = info?.totalSamples ?: 0uL
    if (samples > 0uL) {
        val ms = (samples * 1_000uL) / AUDIO_SAMPLE_RATE.toULong()
        if (ms > 0uL) return ms.toLong()
    }
    return fallbackDurationMs.coerceAtLeast(0L)
}

/**
 * 벽시계 시각(`wallMs`)을 코어 타임라인 앵커로 원음 스트림 위치(ms)로 변환한다.
 * `apps/macos` 및 `weft_core::audio::AudioTimelineSync`의 규칙과 동일하며,
 * 앵커가 없을 때는 [fallbackStartMs] 기준 상대 오프셋으로 폴백한다.
 */
internal fun resolveAnchorStreamMs(
    wallMs: Long,
    info: RetainedAudioInfo?,
    fallbackStartMs: Long,
): Long {
    val anchors = info?.anchors.orEmpty()
    if (anchors.isEmpty()) {
        val raw = (wallMs - fallbackStartMs).coerceAtLeast(0L)
        val maxDuration = resolveAudioDurationMs(info, 0L)
        return if (maxDuration > 0L) raw.coerceAtMost(maxDuration) else raw
    }
    // wallMs 이하인 마지막 앵커를 찾는다.
    var idx = 0
    while (idx < anchors.size && anchors[idx].wallMs <= wallMs) {
        idx++
    }
    val streamMs = if (idx == 0) {
        0L
    } else {
        val current = anchors[idx - 1]
        var pos = current.streamMs + (wallMs - current.wallMs)
        // 일시중지 공백 안에 있는 시각이면 다음 앵커(재개 지점)로 고정한다.
        if (idx < anchors.size) {
            pos = minOf(pos, anchors[idx].streamMs)
        }
        pos.coerceAtLeast(0L)
    }
    val maxDuration = resolveAudioDurationMs(info, 0L)
    return if (maxDuration > 0L) streamMs.coerceAtMost(maxDuration) else streamMs
}

/** 대화의 첫 발화 조각이 원음 파일 안에서 시작되는 위치(ms)를 계산한다. */
internal fun resolveFirstSpeechSeekMs(info: RetainedAudioInfo?, conversation: Conversation): Long {
    val firstWallMs = conversation.segments
        .mapNotNull { segmentTimestampMs(conversation.createdAt, it) }
        .minOrNull()
        ?: return 0L
    return resolveAnchorStreamMs(firstWallMs, info, conversation.createdAt)
}

/** 전체 재생 시작 시 선행 무음이 길면 첫 발화 위치로 건너뛰는 계획을 만든다. */
internal fun planFullAudioPlayback(
    info: RetainedAudioInfo?,
    conversation: Conversation,
    skipLeadingSilence: Boolean = true,
): FullPlayPlan {
    val firstSpeechMs = resolveFirstSpeechSeekMs(info, conversation)
    val shouldSkip = skipLeadingSilence && firstSpeechMs >= LONG_LEADING_SILENCE_MS
    return FullPlayPlan(
        seekMs = if (shouldSkip) firstSpeechMs else 0L,
        skippedLeadingSilence = shouldSkip,
        firstSpeechMs = firstSpeechMs,
    )
}

/** `MediaPlayer` 오류 코드를 로그 진단용 문자열로 포맷한다. */
internal fun formatMediaError(what: Int, extra: Int): String = "what=$what extra=$extra"

/** 16 kHz 모노 PCM16 청크가 완전 무음인지 확인하기 위한 최대 절대 진폭(0..32768). */
internal fun pcmPeakAmplitude(bytes: ByteArray, length: Int = bytes.size): Int {
    val safeLen = length.coerceAtMost(bytes.size) and 1.inv()
    var peak = 0
    var i = 0
    while (i < safeLen) {
        val sample = (bytes[i].toInt() and 0xFF) or (bytes[i + 1].toInt() shl 8)
        val signed = sample.toShort().toInt()
        val mag = abs(signed)
        if (mag > peak) peak = mag
        i += 2
    }
    return peak
}
