package org.libreomi.app.widget

import org.libreomi.app.device.DeviceLink
import org.libreomi.app.device.DeviceOverview
import org.libreomi.app.device.backlogSeconds
import org.libreomi.app.session.SessionProblem
import uniffi.libreomi.Source
import uniffi.libreomi.State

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
) {
    enum class Phase { LISTENING, STARTING, STOPPING, WAITING, OFF, IDLE, PROBLEM }

    enum class Button {
        TURN_ON,
        TURN_OFF,

        /** 위젯에서 켤 수 없다. 앱이 무엇이 필요한지 보인다. */
        OPEN_APP,
    }
}

/** [allowed]는 Omi와 통신할 권한이 있는지. */
fun widgetState(
    session: State?,
    source: Source?,
    problem: SessionProblem?,
    paused: Boolean,
    overview: DeviceOverview,
    held: Int,
    hasDevice: Boolean,
    allowed: Boolean,
): WidgetState {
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
            hasDevice && allowed -> WidgetState.Button.TURN_ON
            else -> WidgetState.Button.OPEN_APP
        },
    )
}
