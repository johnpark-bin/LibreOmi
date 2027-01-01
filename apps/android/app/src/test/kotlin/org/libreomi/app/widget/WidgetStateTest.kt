package org.libreomi.app.widget

import android.content.Intent
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.libreomi.app.resolveLaunchStartSource
import org.libreomi.app.device.DeviceLink
import org.libreomi.app.device.DeviceOverview
import org.libreomi.app.session.SessionProblem
import org.libreomi.app.session.shouldNotifyPhoneMicBlocked
import org.libreomi.app.widget.WidgetState.Button
import org.libreomi.app.widget.WidgetState.Phase
import uniffi.weft.DeviceStorage
import uniffi.weft.Failure
import uniffi.weft.FailureKind
import uniffi.weft.Source
import uniffi.weft.State

class WidgetStateTest {
    private fun state(
        session: State? = null,
        problem: SessionProblem? = null,
        paused: Boolean = false,
        link: DeviceLink = DeviceLink.CONNECTED,
        hasDevice: Boolean = true,
        allowed: Boolean = true,
        overview: DeviceOverview = DeviceOverview(link, battery = 80, checkedAt = 1_000),
    ) = widgetState(session, session?.let { Source.OMI }, problem, paused, overview, 0, hasDevice, allowed)

    private fun shown(state: WidgetState) = state.phase to state.button

    @Test
    fun onlyARunningSessionLooksLikeRecording() {
        assertEquals(Phase.LISTENING to Button.TURN_OFF, shown(state(State.LISTENING)))
        assertEquals(Phase.LISTENING to Button.TURN_OFF, shown(state(State.ANSWERING)))
        assertEquals(Phase.STARTING to Button.TURN_OFF, shown(state(State.STARTING)))
        // 앱이 막 떴거나 대화 사이다.
        assertEquals(Phase.IDLE to Button.TURN_ON, shown(state(null)))
        assertEquals(Phase.IDLE to Button.TURN_ON, shown(state(State.IDLE)))
        assertNull(state(State.IDLE).source)
    }

    @Test
    fun aBlockedStartIsAProblemButALostTranscriberIsNot() {
        assertEquals(Phase.PROBLEM to Button.TURN_ON, shown(state(problem = SessionProblem.ServiceBlocked)))
        assertEquals(Phase.PROBLEM to Button.OPEN_APP, shown(state(problem = SessionProblem.ServiceBlocked, allowed = false)))
        val transcriber = SessionProblem.Transcriber(Failure(FailureKind.RETRYABLE, ""))
        assertEquals(Phase.LISTENING to Button.TURN_OFF, shown(state(State.LISTENING, transcriber)))
    }

    @Test
    fun waitingIsNotOff() {
        assertEquals(Phase.WAITING to Button.TURN_OFF, shown(state(link = DeviceLink.RECONNECTING)))
        assertEquals(Phase.OFF to Button.TURN_ON, shown(state(link = DeviceLink.RECONNECTING, paused = true)))
        // 기다리는 이가 없으면 저절로 시작하지 않는다.
        assertEquals(Phase.IDLE to Button.TURN_ON, shown(state(link = DeviceLink.DISCONNECTED)))
    }

    @Test
    fun withoutADeviceTheAppExplains() {
        assertEquals(Phase.IDLE to Button.OPEN_APP, shown(state(link = DeviceLink.DISCONNECTED, hasDevice = false, paused = true)))
    }

    @Test
    fun largerTextLeavesFewerLines() {
        assertEquals(1, lines(60, 1f))
        assertEquals(3, lines(110, 1f))
        assertEquals(1, lines(110, 2f))
    }

    @Test
    fun theLastCheckIsShownOnlyWhileAway() {
        assertNull(state().checkedAt)
        assertEquals(1_000L, state(link = DeviceLink.DISCONNECTED).checkedAt)
        val storage = DeviceStorage(0uL, 754u, null, null, null)
        assertEquals(754, state(overview = DeviceOverview(DeviceLink.CONNECTED, storage = storage)).backlogSeconds)
    }

    @Test
    fun inputSourceParsesTogglesAndAllowsPhoneMicWithoutSavedOmi() {
        assertEquals(Source.OMI, parseWidgetInputSource(""))
        assertEquals(Source.OMI, parseWidgetInputSource("unknown"))
        assertEquals(Source.PHONE_MIC, parseWidgetInputSource("phone_mic"))
        assertEquals(Source.PHONE_MIC, parseWidgetInputSource(" PHONE_MIC "))
        assertEquals(WIDGET_SOURCE_PHONE_MIC, widgetInputSourceValue(Source.PHONE_MIC))
        assertEquals(WIDGET_SOURCE_OMI, widgetInputSourceValue(Source.OMI))
        assertEquals(Source.PHONE_MIC, nextWidgetInputSource(Source.OMI))
        assertEquals(Source.OMI, nextWidgetInputSource(Source.PHONE_MIC))

        val noDeviceMicAllowed = widgetState(
            session = null,
            source = null,
            problem = null,
            paused = false,
            overview = DeviceOverview(DeviceLink.DISCONNECTED),
            held = 0,
            hasDevice = false,
            allowed = false,
            inputSource = Source.PHONE_MIC,
            micAllowed = true,
        )
        assertEquals(Phase.IDLE to Button.TURN_ON, shown(noDeviceMicAllowed))
        assertEquals(Source.PHONE_MIC, noDeviceMicAllowed.displayedSource)
        assertEquals(true, noDeviceMicAllowed.canToggleSource)

        val noDeviceMicDenied = noDeviceMicAllowed.copy(
            button = widgetState(
                session = null,
                source = null,
                problem = null,
                paused = false,
                overview = DeviceOverview(DeviceLink.DISCONNECTED),
                held = 0,
                hasDevice = false,
                allowed = false,
                inputSource = Source.PHONE_MIC,
                micAllowed = false,
            ).button,
            micAllowed = false,
        )
        assertEquals(Phase.IDLE to Button.OPEN_APP, shown(noDeviceMicDenied))
    }

    @Test
    fun sourceToggleIsBlockedWhileRecordingOrWaiting() {
        for (phase in listOf(Phase.LISTENING, Phase.STARTING, Phase.STOPPING, Phase.WAITING)) {
            assertEquals(phase.name, false, canToggleWidgetSource(phase))
        }
        for (phase in listOf(Phase.IDLE, Phase.OFF, Phase.PROBLEM)) {
            assertEquals(phase.name, true, canToggleWidgetSource(phase))
        }
    }

    @Test
    fun widgetStateExcludesSensitiveFields() {
        val fieldNames = WidgetState::class.java.declaredFields.map { it.name.lowercase() }.toSet()
        val forbidden = listOf("transcript", "segment", "title", "summary", "calendar", "devicename", "deviceid", "address")
        for (name in forbidden) {
            assertEquals("forbidden field $name found", false, fieldNames.any { it.contains(name) })
        }
    }

    @Test
    fun phoneMicTurnOnOpensAppWhileOmiKeepsBackgroundStart() {
        assertEquals(WidgetTurnOnAction.OPEN_APP_AND_START, widgetTurnOnAction(Source.PHONE_MIC))
        assertEquals(WidgetTurnOnAction.START_IN_BACKGROUND, widgetTurnOnAction(Source.OMI))

        assertEquals(true, shouldNotifyPhoneMicBlocked(Source.PHONE_MIC, SessionProblem.ServiceBlocked, inForeground = false))
        assertEquals(false, shouldNotifyPhoneMicBlocked(Source.PHONE_MIC, SessionProblem.ServiceBlocked, inForeground = true))
        assertEquals(false, shouldNotifyPhoneMicBlocked(Source.PHONE_MIC, SessionProblem.MicrophonePermission, inForeground = false))
        assertEquals(false, shouldNotifyPhoneMicBlocked(Source.OMI, SessionProblem.ServiceBlocked, inForeground = false))
    }

    @Test
    fun launchStartSourceIgnoresHistoryAndAllowsOnlyPhoneMic() {
        assertEquals(Source.PHONE_MIC, resolveLaunchStartSource(WIDGET_SOURCE_PHONE_MIC, flags = 0))
        assertEquals(Source.PHONE_MIC, resolveLaunchStartSource(" PHONE_MIC ", flags = Intent.FLAG_ACTIVITY_NEW_TASK))
        assertNull(
            resolveLaunchStartSource(
                WIDGET_SOURCE_PHONE_MIC,
                flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY,
            ),
        )
        assertNull(resolveLaunchStartSource(WIDGET_SOURCE_OMI, flags = 0))
        assertNull(resolveLaunchStartSource(null, flags = 0))
    }
}
