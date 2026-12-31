package org.libreomi.app.ui

import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale
import kotlin.math.roundToLong
import uniffi.weft.Segment

/**
 * 실시간·기록 화면 공통 시각 포맷(`UXD-10`).
 * 모든 표시 시각은 OS 로컬 타임존(테스트에서는 [zone] 주입)을 쓰며 고정 오프셋을 사용하지 않는다.
 */
object TimeFormats {
    private val DATE_MINUTE: DateTimeFormatter = DateTimeFormatter.ofPattern("yyyy-MM-dd HH:mm", Locale.ROOT)
    private val DATE_SECONDS: DateTimeFormatter = DateTimeFormatter.ofPattern("yyyy-MM-dd HH:mm:ss", Locale.ROOT)
    private val TIME_SECONDS: DateTimeFormatter = DateTimeFormatter.ofPattern("HH:mm:ss", Locale.ROOT)

    /** 길이를 `MM:SS`(1시간 이상이면 `H:MM:SS`)로 포맷한다. 음수는 0초로 고정한다. */
    fun formatDurationCompact(durationMs: Long): String {
        val totalSeconds = durationMs.coerceAtLeast(0L) / 1000L
        val hours = totalSeconds / 3600L
        val minutes = (totalSeconds % 3600L) / 60L
        val seconds = totalSeconds % 60L
        return if (hours > 0L) {
            String.format(Locale.ROOT, "%d:%02d:%02d", hours, minutes, seconds)
        } else {
            String.format(Locale.ROOT, "%02d:%02d", minutes, seconds)
        }
    }

    /** 녹음 시작 기준 상대 시각(`+MM:SS`, 1시간 이상이면 `+H:MM:SS`). */
    fun formatRelativeOffset(offsetMs: Long): String = "+${formatDurationCompact(offsetMs)}"

    /** 녹음 시작 날짜·시각(`YYYY-MM-DD HH:mm:ss`). */
    fun formatStartDateTime(startMs: Long, zone: ZoneId = ZoneId.systemDefault()): String =
        Instant.ofEpochMilli(startMs).atZone(zone).format(DATE_SECONDS)

    /** 기록 목록 항목용 날짜·시각과 길이(`YYYY-MM-DD HH:mm · MM:SS`, 1시간 이상이면 `H:MM:SS`). */
    fun formatHistoryItemMeta(
        startMs: Long,
        durationMs: Long,
        zone: ZoneId = ZoneId.systemDefault(),
    ): String {
        val start = Instant.ofEpochMilli(startMs).atZone(zone).format(DATE_MINUTE)
        return "$start · ${formatDurationCompact(durationMs)}"
    }

    /**
     * 대화 상세 헤더용 시작–종료 범위.
     * - 길이가 0 이하: `YYYY-MM-DD HH:mm:ss`
     * - 같은 날: `YYYY-MM-DD HH:mm:ss – HH:mm:ss`
     * - 자정 넘김: `YYYY-MM-DD HH:mm:ss – YYYY-MM-DD HH:mm:ss`
     */
    fun formatConversationHeaderRange(
        startMs: Long,
        durationMs: Long,
        zone: ZoneId = ZoneId.systemDefault(),
    ): String {
        val start = Instant.ofEpochMilli(startMs).atZone(zone)
        val safeDuration = durationMs.coerceAtLeast(0L)
        if (safeDuration == 0L) return start.format(DATE_SECONDS)
        val end = Instant.ofEpochMilli(startMs + safeDuration).atZone(zone)
        val endText = if (start.toLocalDate() == end.toLocalDate()) {
            end.format(TIME_SECONDS)
        } else {
            end.format(DATE_SECONDS)
        }
        return "${start.format(DATE_SECONDS)} – $endText"
    }

    /** 전사 줄 시각(`HH:mm:ss (+MM:SS)`, 1시간 이상이면 `HH:mm:ss (+H:MM:SS)`). */
    fun formatSegmentTimestamp(
        segmentAtMs: Long,
        recordingStartMs: Long,
        zone: ZoneId = ZoneId.systemDefault(),
    ): String {
        val abs = Instant.ofEpochMilli(segmentAtMs).atZone(zone).format(TIME_SECONDS)
        val rel = formatRelativeOffset(segmentAtMs - recordingStartMs)
        return "$abs ($rel)"
    }

    /**
     * 실시간 녹음 시작 시각 추정.
     * 화면이 뒤늦게 열렸더라도 첫 전사 조각의 `startAt`에서 상대 초를 빼 더 이른 시작 시각을 복원한다.
     */
    fun resolveLiveStartMs(observedStartMs: Long, segments: List<Segment>): Long {
        val first = segments.firstOrNull() ?: return observedStartMs
        val firstAt = first.startAt ?: return observedStartMs
        val inferredStart = if (first.start.isFinite() && first.start >= 0.0) {
            firstAt - (first.start * 1000.0).roundToLong()
        } else {
            firstAt
        }
        return minOf(observedStartMs, inferredStart)
    }

    /** 실시간 전사문 빠른 전체 복사용 텍스트. */
    fun formatLiveTranscriptForCopy(
        startedAtMs: Long,
        segments: List<Segment>,
        speakerLabel: (Long) -> String,
        zone: ZoneId = ZoneId.systemDefault(),
    ): String {
        val header = formatStartDateTime(startedAtMs, zone)
        val lines = segments.mapNotNull { seg ->
            val body = seg.text.trim()
            if (body.isEmpty()) return@mapNotNull null
            val who = speakerLabel(seg.speakerId)
            val atMs = segmentTimestampMs(startedAtMs, seg)
            if (atMs != null) {
                "[${formatSegmentTimestamp(atMs, startedAtMs, zone)}] $who: $body"
            } else {
                "$who: $body"
            }
        }
        return if (lines.isEmpty()) header else "$header\n\n${lines.joinToString("\n")}"
    }
}
