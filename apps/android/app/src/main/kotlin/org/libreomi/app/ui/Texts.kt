package org.libreomi.app.ui

import android.content.Context
import android.content.res.Configuration
import android.content.res.Resources
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.runtime.Composable
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import java.time.Instant
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import java.time.temporal.ChronoUnit
import java.util.Locale
import kotlin.math.roundToLong
import org.libreomi.app.R
import org.libreomi.app.device.DeviceError
import org.libreomi.app.device.DeviceOverview
import org.libreomi.app.device.SdFailureReason
import org.libreomi.app.device.backlogSeconds
import org.libreomi.app.inference.ModelFailure
import org.libreomi.app.session.BUTTON_TOGGLE_SOURCE_OMI
import org.libreomi.app.session.SessionProblem
import org.libreomi.app.session.parseButtonToggleSource
import uniffi.weft.Backend
import uniffi.weft.ButtonAction
import uniffi.weft.Conversation
import uniffi.weft.CopyOptions
import uniffi.weft.CopyPreset
import uniffi.weft.CoreException
import uniffi.weft.Failure
import uniffi.weft.FailureKind
import uniffi.weft.Job
import uniffi.weft.Marker
import uniffi.weft.MarkerKind
import uniffi.weft.QueueInfo
import uniffi.weft.Segment
import uniffi.weft.Settings
import uniffi.weft.Source

/** 화면 밖에서 만들어 두고 보일 때 언어를 정하는 문구. */
typealias UiText = Resources.() -> String

fun text(@StringRes id: Int, vararg args: Any): UiText = { getString(id, *args) }

/** 설정에서 고른 앱 언어를 입힌 컨텍스트. 비어 있으면 시스템을 따른다. */
fun Context.withLanguage(language: String): Context {
    if (language.isEmpty()) return this
    val override = Configuration().apply { setLocale(Locale.forLanguageTag(language)) }
    return createConfigurationContext(override)
}

/** 지금 보이는 문구의 언어. 지원하지 않는 시스템 언어면 영어라 날짜도 영어로 쓴다. */
val Resources.shownLocale: Locale get() = Locale.forLanguageTag(getString(R.string.locale_tag))

// --- 실패 ---------------------------------------------------------------------

/** 업체가 준 이유처럼 번역할 수 없는 설명은 [detail]로 따로 보인다. */
data class Problem(@param:StringRes val text: Int, val detail: String? = null)

fun Problem.toText(): UiText = { if (detail.isNullOrBlank()) getString(text) else "${getString(text)} ($detail)" }

fun Failure.problem(): Problem = failure(kind, message)

private fun isOverloadedError(message: String): Boolean = message.contains("overloaded", ignoreCase = true)

private fun isModelNotReadyError(message: String): Boolean = message.contains("model_not_ready", ignoreCase = true)

private fun failure(kind: FailureKind, message: String): Problem = when (kind) {
    FailureKind.RETRYABLE -> when {
        isOverloadedError(message) -> Problem(R.string.failure_overloaded, message)
        isModelNotReadyError(message) -> Problem(R.string.failure_model_not_ready, message)
        else -> Problem(R.string.failure_retryable, message)
    }
    FailureKind.PERMANENT -> Problem(R.string.failure_permanent, message)
    FailureKind.BLOCKED_BY_POLICY -> Problem(R.string.failure_blocked_by_policy, message)
    FailureKind.CANCELLED -> Problem(R.string.failure_cancelled)
    FailureKind.NOT_CONFIGURED -> when (message) {
        "key" -> Problem(R.string.failure_no_key)
        "address" -> Problem(R.string.failure_no_address)
        "token" -> Problem(R.string.failure_no_token)
        "server profile" -> Problem(R.string.failure_no_server_profile)
        "model" -> Problem(R.string.failure_no_model)
        "stt model" -> Problem(R.string.failure_no_stt_model)
        "stt vad model" -> Problem(R.string.failure_no_stt_vad_model)
        "tinylid model" -> Problem(R.string.failure_no_tinylid_model)
        "llm model" -> Problem(R.string.failure_no_llm_model)
        "vault folder" -> Problem(R.string.failure_no_folder)
        "note path rule" -> Problem(R.string.failure_path_rule)
        else -> Problem(R.string.failure_not_configured, message)
    }
}

fun CoreException.problem(): Problem = when (this) {
    is CoreException.Storage -> Problem(R.string.error_storage, reason)
    is CoreException.Busy -> Problem(R.string.error_busy)
    is CoreException.UnsupportedCodec -> Problem(R.string.error_codec)
    is CoreException.NothingPending -> Problem(R.string.error_nothing_pending)
    is CoreException.BadBackup -> Problem(R.string.error_bad_backup, reason)
    is CoreException.Secret -> Problem(R.string.error_secret)
    is CoreException.Backend -> failure(kind, reason)
    is CoreException.Stopped -> Problem(R.string.error_stopped)
}

/** 대기열은 실패를 문장으로만 남긴다. 코어의 `BackendError` 표기에서 종류를 되찾는다. */
fun Job.problem(): Problem? {
    val error = lastError ?: return null
    val missing = error.removePrefix("not configured: ")
    val blocked = error.removePrefix("blocked by egress policy: ")
    return when {
        missing != error -> failure(FailureKind.NOT_CONFIGURED, missing)
        blocked != error -> failure(FailureKind.BLOCKED_BY_POLICY, blocked)
        error == "note was edited outside the app" -> Problem(R.string.queue_note_edited)
        error == "daily note has no usable markers" -> Problem(R.string.queue_daily_markers)
        error == "daily note was updated but not moved to the new path" -> Problem(R.string.queue_daily_not_moved)
        error == "no speech was recognized" -> Problem(R.string.queue_no_speech)
        held -> Problem(R.string.queue_held_reason, error)
        isOverloadedError(error) -> Problem(R.string.queue_overloaded_reason, error)
        isModelNotReadyError(error) -> Problem(R.string.queue_model_not_ready_reason, error)
        else -> Problem(R.string.queue_retry_reason, error)
    }
}

fun SessionProblem.problem(): Problem = when (this) {
    SessionProblem.NotConnected -> Problem(R.string.problem_not_connected)
    SessionProblem.MicrophonePermission -> Problem(R.string.permission_microphone_denied)
    SessionProblem.MicrophoneFailed -> Problem(R.string.problem_microphone)
    SessionProblem.ServiceBlocked -> Problem(R.string.problem_service)
    SessionProblem.UnsupportedCodec -> Problem(R.string.error_codec)
    SessionProblem.Storage -> Problem(R.string.problem_storage)
    is SessionProblem.Start -> failure.problem()
    is SessionProblem.Transcriber -> failure.problem()
}

@StringRes
fun DeviceError.text(): Int = when (this) {
    DeviceError.BLUETOOTH_OFF -> R.string.device_error_bluetooth_off
    DeviceError.PERMISSION -> R.string.permission_bluetooth_denied
    DeviceError.MTU_TOO_SMALL -> R.string.device_error_mtu
    DeviceError.NOT_AN_OMI -> R.string.device_error_not_omi
    DeviceError.UNSUPPORTED_CODEC -> R.string.error_codec
    DeviceError.TIMEOUT -> R.string.device_error_timeout
    DeviceError.FAILED -> R.string.device_error_failed
}

@StringRes
fun SdFailureReason.text(): Int = when (this) {
    SdFailureReason.DISCONNECTED -> R.string.sd_error_disconnected
    SdFailureReason.STALLED -> R.string.sd_error_stalled
    SdFailureReason.INCOMPLETE -> R.string.sd_error_incomplete
    SdFailureReason.DEVICE -> R.string.sd_error_device
    SdFailureReason.DISK -> R.string.sd_error_disk
    SdFailureReason.UNSUPPORTED_CODEC -> R.string.error_codec
}

@StringRes
fun ModelFailure.text(): Int = when (this) {
    ModelFailure.NETWORK -> R.string.models_error_network
    ModelFailure.TLS -> R.string.models_error_tls
    ModelFailure.NO_SPACE -> R.string.models_error_space
    ModelFailure.CORRUPT -> R.string.models_error_corrupt
    ModelFailure.STORAGE -> R.string.models_error_storage
}

@StringRes
fun Backend.label(): Int = when (this) {
    Backend.ON_DEVICE -> R.string.backend_on_device
    Backend.CLOUD -> R.string.backend_cloud
    Backend.SERVER -> R.string.backend_server
    Backend.DISABLED -> R.string.backend_disabled
    Backend.ACP -> R.string.backend_acp
}

@StringRes
fun Source.label(): Int = when (this) {
    Source.OMI -> R.string.source_omi
    Source.PHONE_MIC -> R.string.source_phone
    Source.SDCARD -> R.string.source_sd
}

val DEFAULT_SINGLE_TAP_ACTION: ButtonAction = ButtonAction.ASK
val DEFAULT_DOUBLE_TAP_ACTION: ButtonAction = ButtonAction.SAVE_CONVERSATION
const val DEFAULT_BUTTON_TOGGLE_SOURCE: String = BUTTON_TOGGLE_SOURCE_OMI

@StringRes
fun ButtonAction.label(): Int = when (this) {
    ButtonAction.NONE -> R.string.button_action_none
    ButtonAction.TOGGLE_RECORDING -> R.string.button_action_toggle_recording
    ButtonAction.SAVE_CONVERSATION -> R.string.button_action_save
    ButtonAction.ASK -> R.string.button_action_ask
}

@StringRes
fun ButtonAction.description(): Int = when (this) {
    ButtonAction.NONE -> R.string.button_action_none_hint
    ButtonAction.TOGGLE_RECORDING -> R.string.button_action_toggle_recording_hint
    ButtonAction.SAVE_CONVERSATION -> R.string.button_action_save_hint
    ButtonAction.ASK -> R.string.button_action_ask_hint
}

fun Settings.hasDefaultButtonActions(): Boolean =
    buttonSingleTap == DEFAULT_SINGLE_TAP_ACTION &&
        buttonDoubleTap == DEFAULT_DOUBLE_TAP_ACTION &&
        parseButtonToggleSource(buttonToggleSource) == Source.OMI

fun Settings.resetButtonActions(): Settings = copy(
    buttonSingleTap = DEFAULT_SINGLE_TAP_ACTION,
    buttonDoubleTap = DEFAULT_DOUBLE_TAP_ACTION,
    buttonToggleSource = DEFAULT_BUTTON_TOGGLE_SOURCE,
)

fun buttonSummaryText(resources: Resources, settings: Settings): String = resources.getString(
    R.string.button_summary,
    resources.getString(settings.buttonSingleTap.label()),
    resources.getString(settings.buttonDoubleTap.label()),
)

/** 끊긴 기기에서 마지막으로 읽은 것. 이어진 적이 없으면 null. */
@Composable
fun lastSeen(overview: DeviceOverview): String? {
    val at = overview.checkedAt ?: return null
    val resources = LocalResources.current
    return listOfNotNull(
        stringResource(R.string.device_last_seen, Clock(resources).past(at)),
        overview.battery?.let { stringResource(R.string.live_battery, it) },
        overview.backlogSeconds?.let { stringResource(R.string.storage_pending, resources.duration(it * 1000L)) },
    ).joinToString(" · ")
}

// --- 시각과 양 ----------------------------------------------------------------

/** 화면에 시각을 쓰는 데 필요한 것. 시험에서는 시각과 시간대를 정해 넣는다. */
class Clock(
    private val resources: Resources,
    private val now: Long = System.currentTimeMillis(),
    private val zone: ZoneId = ZoneId.systemDefault(),
) {
    private val locale = resources.shownLocale

    private fun local(ms: Long): LocalDateTime = LocalDateTime.ofInstant(Instant.ofEpochMilli(ms), zone)

    private fun time(at: LocalDateTime) = at.format(DateTimeFormatter.ofPattern("HH:mm"))

    /** 기록과 메모리: 오늘은 시각, 어제, 7일 안은 며칠 전, 그 밖은 날짜. */
    fun past(ms: Long): String {
        val at = local(ms)
        return when (val days = daysBetween(at.toLocalDate(), local(now).toLocalDate())) {
            0L -> resources.getString(R.string.date_today_at, time(at))
            1L -> resources.getString(R.string.date_yesterday)
            in 2L..6L -> resources.getString(R.string.date_days_ago, days.toInt())
            else -> at.format(DateTimeFormatter.ofLocalizedDate(FormatStyle.MEDIUM).withLocale(locale))
        }
    }

    /** 기한과 재시도 시각: 오늘, 내일, 7일 안의 앞날은 요일, 그 밖은 월과 일. */
    fun due(ms: Long): String {
        val at = local(ms)
        val today = local(now).toLocalDate()
        val day = when (daysBetween(today, at.toLocalDate())) {
            0L -> resources.getString(R.string.date_today)
            1L -> resources.getString(R.string.date_tomorrow)
            in 2L..6L -> at.format(DateTimeFormatter.ofPattern("EEEE", locale))
            else -> {
                val pattern = if (at.year == today.year) R.string.date_pattern_day else R.string.date_pattern_year
                at.format(DateTimeFormatter.ofPattern(resources.getString(pattern), locale))
            }
        }
        return "$day ${time(at)}"
    }

    fun full(ms: Long): String {
        val at = local(ms)
        return "${at.format(DateTimeFormatter.ofLocalizedDate(FormatStyle.LONG).withLocale(locale))} ${time(at)}"
    }

    /** 전사 조각용 시분초(24시간제). */
    fun timeWithSeconds(ms: Long): String = formatTimeSeconds(ms, zone)

    /** 기록 목록용 날짜 + 시작–종료 시분초 범위. 길이가 0이면 시작 시각만 쓴다. */
    fun historyRange(startMs: Long, durationMs: Long): String {
        val at = local(startMs)
        val range = formatTimeRange(startMs, durationMs, zone)
        return when (val days = daysBetween(at.toLocalDate(), local(now).toLocalDate())) {
            0L -> resources.getString(R.string.date_today_at, range)
            1L -> resources.getString(R.string.date_yesterday_at, range)
            in 2L..6L -> resources.getString(R.string.date_days_ago_at, days.toInt(), range)
            else -> "${at.format(DateTimeFormatter.ofLocalizedDate(FormatStyle.MEDIUM).withLocale(locale))} $range"
        }
    }

    /** 대화 상세 헤더용 전체 날짜 + 시작–종료 시분초 범위. 자정을 넘겨도 시작 날짜 기준이다. */
    fun fullRange(startMs: Long, durationMs: Long): String {
        val at = local(startMs)
        val range = formatTimeRange(startMs, durationMs, zone)
        return "${at.format(DateTimeFormatter.ofLocalizedDate(FormatStyle.LONG).withLocale(locale))} $range"
    }
}

private val TIME_SECONDS_FORMAT: DateTimeFormatter = DateTimeFormatter.ofPattern("HH:mm:ss")

/** 벽시계 시각을 24시간제 `HH:mm:ss`로 바꾼다. */
fun formatTimeSeconds(ms: Long, zone: ZoneId = ZoneId.systemDefault()): String =
    LocalDateTime.ofInstant(Instant.ofEpochMilli(ms), zone).format(TIME_SECONDS_FORMAT)

/** 시작 시각과 길이로 `HH:mm:ss–HH:mm:ss` 범위를 만든다. 길이가 0 이하이면 시작 시각만 돌려준다. */
fun formatTimeRange(startMs: Long, durationMs: Long, zone: ZoneId = ZoneId.systemDefault()): String {
    val start = formatTimeSeconds(startMs, zone)
    val safeDuration = durationMs.coerceAtLeast(0L)
    if (safeDuration == 0L) return start
    val end = formatTimeSeconds(startMs + safeDuration, zone)
    return "$start–$end"
}

/**
 * 대화 상세 헤더의 길이. 조각에 `endAt`이 있으면 코어 날짜 노트와 같게 가장 늦은 `endAt - createdAt`을,
 * 옛 백업처럼 없으면 상대 시각(`last.end - first.start`)을 쓴다.
 */
fun conversationDurationMs(conversation: Conversation): Long {
    val segments = conversation.segments
    if (segments.isEmpty()) return 0L
    val maxEndAt = segments.mapNotNull { it.endAt }.maxOrNull()
    if (maxEndAt != null) return (maxEndAt - conversation.createdAt).coerceAtLeast(0L)
    return ((segments.last().end - segments.first().start) * 1000.0).roundToLong().coerceAtLeast(0L)
}

/**
 * 전사 조각의 벽시계 시각. `startAt`이 없으면 `createdAt + round(start * 1000)`으로 계산한다.
 * `start`가 유한한 수가 아니면 시각을 생략하도록 `null`을 돌려준다.
 */
fun segmentTimestampMs(conversationCreatedAt: Long, segment: Segment): Long? {
    segment.startAt?.let { return it }
    if (!segment.start.isFinite()) return null
    return conversationCreatedAt + (segment.start * 1000.0).roundToLong()
}

/** 24시간이 아니라 달력의 날짜로 센다. */
fun daysBetween(from: LocalDate, to: LocalDate): Long = ChronoUnit.DAYS.between(from, to)

fun Resources.duration(ms: Long): String {
    val seconds = (ms / 1000).coerceAtLeast(0)
    return when {
        seconds >= 3600 -> getString(R.string.duration_hours, (seconds / 3600).toInt(), (seconds % 3600 / 60).toInt())
        seconds >= 60 -> getString(R.string.duration_minutes, (seconds / 60).toInt(), (seconds % 60).toInt())
        else -> getString(R.string.duration_seconds, seconds.toInt())
    }
}

/** 자체 서버 `/v1/info`의 대기열 상태를 연결 시험 결과 한 줄로 요약한다. */
fun queueInfoSummary(resources: Resources, queue: QueueInfo): String {
    val queued = queue.queued.toInt()
    val running = queue.running.toInt()
    val pendingAudioMs = queue.pendingAudioMs.toLong()
    return when {
        queue.overloaded && pendingAudioMs > 0L ->
            resources.getString(R.string.server_queue_overloaded_audio, queued, running, resources.duration(pendingAudioMs))
        queue.overloaded ->
            resources.getString(R.string.server_queue_overloaded, queued, running)
        pendingAudioMs > 0L ->
            resources.getString(R.string.server_queue_status_audio, queued, running, resources.duration(pendingAudioMs))
        else ->
            resources.getString(R.string.server_queue_status, queued, running)
    }
}

fun Resources.megabytes(bytes: Long): String = getString(R.string.size_mb, (bytes + 500_000) / 1_000_000)

// --- 마커, 화자 이름, 대화 전체 복사 -----------------------------------------

const val REDACTED_MASK = "[REDACTED]"

@StringRes
fun MarkerKind.label(): Int = when (this) {
    MarkerKind.DECISION -> R.string.marker_kind_decision
    MarkerKind.ACTION -> R.string.marker_kind_action
    MarkerKind.QUESTION -> R.string.marker_kind_question
    MarkerKind.BOOKMARK -> R.string.marker_kind_bookmark
}

@DrawableRes
fun MarkerKind.icon(): Int = when (this) {
    MarkerKind.DECISION -> R.drawable.ic_circle_check
    MarkerKind.ACTION -> R.drawable.ic_list_checks
    MarkerKind.QUESTION -> R.drawable.ic_info
    MarkerKind.BOOKMARK -> R.drawable.ic_bookmark
}

@StringRes
fun CopyPreset.label(): Int = when (this) {
    CopyPreset.MEETING_FULL -> R.string.copy_preset_meeting_full
    CopyPreset.TRANSCRIPT_ONLY -> R.string.copy_preset_transcript_only
}

@StringRes
fun CopyPreset.hint(): Int = when (this) {
    CopyPreset.MEETING_FULL -> R.string.copy_preset_meeting_full_hint
    CopyPreset.TRANSCRIPT_ONLY -> R.string.copy_preset_transcript_only_hint
}

/** 로케일 태그 기준으로 전체 복사 기본 옵션을 만든다. */
fun defaultCopyOptions(
    localeTag: String,
    mergeConsecutiveSpeaker: Boolean = true,
    useCorrectedText: Boolean = true,
): CopyOptions = CopyOptions(
    mergeConsecutiveSpeaker = mergeConsecutiveSpeaker,
    useCorrectedText = useCorrectedText,
    korean = localeTag.lowercase(Locale.ROOT).startsWith("ko"),
)

/** 현재 시간대의 UTC 오프셋(분). */
fun tzOffsetMinutesAt(atMs: Long, zone: ZoneId = ZoneId.systemDefault()): Int =
    zone.rules.getOffset(Instant.ofEpochMilli(atMs)).totalSeconds / 60

/** 화자 표시명. `speakerNames`에 비어 있지 않은 이름이 있으면 그 값을, 없으면 기본 번호 라벨을 쓴다. */
fun resolveSpeakerName(
    speakerId: Long,
    speakerNames: Map<Long, String>,
    fallback: (Int) -> String,
): String = speakerNames[speakerId]?.trim()?.takeIf { it.isNotEmpty() } ?: fallback(speakerId.toInt() + 1)

/** 대화에 등장하거나 이름이 지정된 화자 ID 목록(오름차순 중복 제거). */
fun conversationSpeakerIds(conversation: Conversation): List<Long> =
    (conversation.segments.map { it.speakerId } + conversation.speakerNames.keys).distinct().sorted()

/** 마커 표시 문자열. 메모가 비면 `[유형]`, 있으면 `[유형] 메모` 형식이다. */
fun markerDisplayText(kindLabel: String, note: String): String {
    val trimmed = note.trim()
    return if (trimmed.isEmpty()) "[$kindLabel]" else "[$kindLabel] $trimmed"
}

/** 전사 조각과 마커를 시간순으로 섞은 항목. */
sealed interface ConversationTimelineItem {
    val sortMs: Long

    data class SegmentItem(val index: Int, val segment: Segment, val atMs: Long?) : ConversationTimelineItem {
        override val sortMs: Long = atMs ?: Long.MAX_VALUE
    }

    data class MarkerItem(val marker: Marker) : ConversationTimelineItem {
        override val sortMs: Long = marker.atMs
    }
}

/** 전사 조각과 마커를 시각 순으로 정렬한다. 같은 시각이면 전사 조각이 마커보다 먼저 온다. */
fun mergeConversationTimeline(
    createdAt: Long,
    segments: List<Segment>,
    markers: List<Marker>,
): List<ConversationTimelineItem> {
    val segmentItems = segments.mapIndexed { index, segment ->
        ConversationTimelineItem.SegmentItem(index, segment, segmentTimestampMs(createdAt, segment))
    }
    val markerItems = markers.map { ConversationTimelineItem.MarkerItem(it) }
    return (segmentItems + markerItems).sortedWith(
        compareBy<ConversationTimelineItem> { it.sortMs }
            .thenBy { if (it is ConversationTimelineItem.SegmentItem) 0 else 1 }
            .thenBy {
                when (it) {
                    is ConversationTimelineItem.SegmentItem -> it.index.toLong()
                    is ConversationTimelineItem.MarkerItem -> it.marker.id
                }
            },
    )
}
