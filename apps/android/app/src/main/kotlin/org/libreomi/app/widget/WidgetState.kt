package org.libreomi.app.widget

import org.libreomi.app.device.DeviceLink
import org.libreomi.app.device.DeviceOverview
import org.libreomi.app.device.backlogSeconds
import org.libreomi.app.session.SessionProblem
import uniffi.weft.Source
import uniffi.weft.State

const val WIDGET_SOURCE_OMI = "omi"
const val WIDGET_SOURCE_PHONE_MIC = "phone_mic"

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
) {
    /** 배지에 보일 입력 소스(녹음 중이면 실제 소스, 아니면 선택된 소스). */
    val displayedSource: Source get() = source ?: inputSource

    /** 지금 입력 소스 배지를 눌러 전환할 수 있는지. */
    val canToggleSource: Boolean get() = canToggleWidgetSource(phase)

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
        held = held,
        button = when {
            running || phase == WidgetState.Phase.WAITING -> WidgetState.Button.TURN_OFF
            canStartWidgetSource(normalizedSource, hasDevice, allowed, micAllowed) -> WidgetState.Button.TURN_ON
            else -> WidgetState.Button.OPEN_APP
        },
        inputSource = normalizedSource,
        micAllowed = micAllowed,
    )
}
