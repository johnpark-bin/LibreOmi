package org.libreomi.app.widget

import org.libreomi.app.device.DeviceLink
import org.libreomi.app.device.DeviceOverview
import org.libreomi.app.device.backlogSeconds
import org.libreomi.app.session.SessionProblem
import org.libreomi.app.ui.determinateProgress
import org.libreomi.app.ui.hasActiveBatch
import org.libreomi.app.ui.queueEtaDisplayMs
import org.libreomi.app.ui.queueProgressPercent
import uniffi.weft.QueueProgress
import uniffi.weft.Source
import uniffi.weft.State

const val WIDGET_SOURCE_OMI = "omi"
const val WIDGET_SOURCE_PHONE_MIC = "phone_mic"

/** 빠른 녹음 위젯을 가로형(2×1)으로 펼치는 폭 기준(dp). */
const val QUICK_WIDE_DP = 110

/** 위젯에 노출하는 비민감 처리 대기열 지표. 작업 대상·전사·제목·요약은 담지 않는다. */
data class WidgetQueueState(
    val completed: Int = 0,
    val active: Int = 0,
    val queued: Int = 0,
    val held: Int = 0,
    /** 확정 진행률(0..100). 완료 건이나 실행 중 세부 진행률이 없으면 null. */
    val progressPct: Int? = null,
    /** 남은 예상 시간(초). 0보다 큰 값은 최소 1초로 올리고 추정 불가면 null. */
    val etaSeconds: Long? = null,
)

/** 코어 `QueueProgress`에서 위젯용 비민감 지표만 추출한다. */
fun widgetQueueState(progress: QueueProgress): WidgetQueueState {
    if (!progress.hasActiveBatch()) {
        return WidgetQueueState(held = progress.held.toInt())
    }
    val determinate = progress.determinateProgress()
    val etaSeconds = progress.etaMs?.let { etaMs ->
        (queueEtaDisplayMs(etaMs) / 1_000L).coerceAtLeast(0L)
    }
    return WidgetQueueState(
        completed = progress.completed.toInt(),
        active = progress.active.toInt(),
        queued = progress.queued.toInt(),
        held = progress.held.toInt(),
        progressPct = determinate?.let(::queueProgressPercent),
        etaSeconds = etaSeconds,
    )
}

/** `StatusWidget`에서 제목 아래에 배치할 보조 줄 종류. */
enum class StatusLine { QUEUE, BACKLOG, DEVICE }

/**
 * `StatusWidget` 높이 제한(`maxLines`)에 따라 표시할 줄을 우선순위로 고른다.
 * 진행·대기·보류가 1건 이상이면 4×1(1줄)에서도 대기열 요약이 밀려 사라지지 않도록 최우선으로 둔다.
 */
fun statusWidgetLines(state: WidgetState, maxLines: Int): List<StatusLine> {
    if (maxLines <= 0) return emptyList()
    return buildList {
        if (state.hasQueueActivity) add(StatusLine.QUEUE)
        if (state.backlogSeconds != null) add(StatusLine.BACKLOG)
        add(StatusLine.DEVICE)
    }.take(maxLines)
}

enum class QuickRecordLayout { COMPACT, WIDE }

fun quickRecordLayout(widthDp: Int): QuickRecordLayout =
    if (widthDp >= QUICK_WIDE_DP) QuickRecordLayout.WIDE else QuickRecordLayout.COMPACT

fun quickRecordShowCompactSource(heightDp: Int, fontScale: Float): Boolean =
    heightDp / fontScale >= 74f

/** 설정 문자열(`widget_input_source`)을 위젯 입력 소스로 해석한다. 빈 값/알 수 없는 값은 Omi다. */
fun parseWidgetInputSource(raw: String): Source =
    if (raw.trim().equals(WIDGET_SOURCE_PHONE_MIC, ignoreCase = true)) Source.PHONE_MIC else Source.OMI

/** 위젯 입력 소스를 `Settings.widgetInputSource` 저장 문자열로 바꾼다. */
fun widgetInputSourceValue(source: Source): String =
    if (source == Source.PHONE_MIC) WIDGET_SOURCE_PHONE_MIC else WIDGET_SOURCE_OMI

/** `Omi` ↔ `휴대폰 마이크` 즉시 전환 대상. */
fun nextWidgetInputSource(current: Source): Source =
    if (current == Source.PHONE_MIC) Source.OMI else Source.PHONE_MIC

/** 위젯에서 녹음 시작 버튼을 눌렀을 때 OS 백그라운드 제한에 따른 실행 경로. */
enum class WidgetTurnOnAction {
    /** Omi는 기존 백그라운드 브로드캐스트로 FGS를 시작한다. */
    START_IN_BACKGROUND,
    /** 휴대폰 마이크는 Android 12+ 백그라운드 FGS 제한을 피해 앱을 포그라운드로 열어 시작한다. */
    OPEN_APP_AND_START,
}

fun widgetTurnOnAction(inputSource: Source): WidgetTurnOnAction =
    if (inputSource == Source.PHONE_MIC) {
        WidgetTurnOnAction.OPEN_APP_AND_START
    } else {
        WidgetTurnOnAction.START_IN_BACKGROUND
    }

/** 녹음 중·시작 중·종료 중·기기 대기 중에는 위젯 소스 전환을 막는다. */
fun canToggleWidgetSource(phase: WidgetState.Phase): Boolean = when (phase) {
    WidgetState.Phase.LISTENING,
    WidgetState.Phase.STARTING,
    WidgetState.Phase.STOPPING,
    WidgetState.Phase.WAITING,
    -> false
    WidgetState.Phase.OFF,
    WidgetState.Phase.IDLE,
    WidgetState.Phase.PROBLEM,
    -> true
}

/** 선택한 위젯 입력 소스를 위젯에서 바로 시작할 수 있는지 판별한다. */
fun canStartWidgetSource(
    inputSource: Source,
    hasDevice: Boolean,
    bluetoothAllowed: Boolean,
    micAllowed: Boolean,
): Boolean = when (inputSource) {
    Source.OMI -> hasDevice && bluetoothAllowed
    Source.PHONE_MIC -> micAllowed
    Source.SDCARD -> false
}

/** 위젯에 보이는 것 전부. 대화의 내용과 기기 식별자는 넣지 않는다. */
data class WidgetState(
    val phase: Phase,
    /** 듣고 있을 때 무엇이 듣는지. */
    val source: Source? = null,
    val hasDevice: Boolean = false,
    val connected: Boolean = false,
    val battery: Int? = null,
    val checkedAt: Long? = null,
    val backlogSeconds: Int? = null,
    /** 처리 대기열에서 사용자를 기다리는 작업 수. */
    val held: Int = 0,
    val button: Button,
    /** 대기 상태에서 위젯이 시작할 입력 소스(`Omi` 또는 `휴대폰 마이크`). */
    val inputSource: Source = Source.OMI,
    /** 휴대폰 마이크 권한 허용 여부. */
    val micAllowed: Boolean = false,
    /** 처리 대기열에서 지금 실행 중인 작업 수. */
    val active: Int = 0,
    /** 처리 대기열에서 차례를 기다리는 작업 수. */
    val queued: Int = 0,
    /** 현재 배치에서 완료한 작업 수. */
    val completed: Int = 0,
    /** 확정 진행률(0..100). 세부 신호가 없으면 null. */
    val progressPct: Int? = null,
    /** 남은 예상 시간(초). 추정 불가면 null. */
    val etaSeconds: Long? = null,
) {
    /** 배지에 보일 입력 소스(녹음 중이면 실제 소스, 아니면 선택된 소스). */
    val displayedSource: Source get() = source ?: inputSource

    /** 지금 입력 소스 배지를 눌러 전환할 수 있는지. */
    val canToggleSource: Boolean get() = canToggleWidgetSource(phase)

    /** 실행 중이거나 대기 중인 비보류 작업이 있는지. */
    val hasActiveQueue: Boolean get() = active > 0 || queued > 0

    /** 진행·대기·보류 중 하나라도 1건 이상 있는지. */
    val hasQueueActivity: Boolean get() = active > 0 || queued > 0 || held > 0

    val queueTotal: Int get() = completed + active + queued

    enum class Phase { LISTENING, STARTING, STOPPING, WAITING, OFF, IDLE, PROBLEM }

    enum class Button {
        TURN_ON,
        TURN_OFF,

        /** 위젯에서 켤 수 없다. 앱이 무엇이 필요한지 보인다. */
        OPEN_APP,
    }
}

/** [allowed]는 Omi와 통신할 권한이 있는지, [micAllowed]는 휴대폰 마이크 권한이 있는지. */
fun widgetState(
    session: State?,
    source: Source?,
    problem: SessionProblem?,
    paused: Boolean,
    overview: DeviceOverview,
    held: Int,
    hasDevice: Boolean,
    allowed: Boolean,
    inputSource: Source = Source.OMI,
    micAllowed: Boolean = false,
    queue: WidgetQueueState = WidgetQueueState(held = held),
): WidgetState {
    val normalizedSource = if (inputSource == Source.PHONE_MIC) Source.PHONE_MIC else Source.OMI
    val running = session != null && session != State.IDLE
    val phase = when {
        session == State.STARTING -> WidgetState.Phase.STARTING
        session == State.STOPPING -> WidgetState.Phase.STOPPING
        // 전사가 끊겨도 녹음은 이어진다.
        running -> WidgetState.Phase.LISTENING
        problem != null && problem !is SessionProblem.Transcriber -> WidgetState.Phase.PROBLEM
        paused && hasDevice -> WidgetState.Phase.OFF
        hasDevice && (overview.link == DeviceLink.CONNECTING || overview.link == DeviceLink.RECONNECTING) -> WidgetState.Phase.WAITING
        else -> WidgetState.Phase.IDLE
    }
    return WidgetState(
        phase = phase,
        source = source.takeIf { running },
        hasDevice = hasDevice,
        connected = overview.link == DeviceLink.CONNECTED,
        battery = overview.battery,
        checkedAt = overview.checkedAt.takeIf { overview.link != DeviceLink.CONNECTED },
        backlogSeconds = overview.backlogSeconds,
        held = queue.held,
        button = when {
            running || phase == WidgetState.Phase.WAITING -> WidgetState.Button.TURN_OFF
            canStartWidgetSource(normalizedSource, hasDevice, allowed, micAllowed) -> WidgetState.Button.TURN_ON
            else -> WidgetState.Button.OPEN_APP
        },
        inputSource = normalizedSource,
        micAllowed = micAllowed,
        active = queue.active,
        queued = queue.queued,
        completed = queue.completed,
        progressPct = queue.progressPct,
        etaSeconds = queue.etaSeconds,
    )
}
