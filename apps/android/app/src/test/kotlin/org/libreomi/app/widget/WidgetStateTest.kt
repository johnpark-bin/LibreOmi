package org.libreomi.app.widget

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.libreomi.app.device.DeviceLink
import org.libreomi.app.device.DeviceOverview
import org.libreomi.app.session.SessionProblem
import org.libreomi.app.widget.WidgetState.Button
import org.libreomi.app.widget.WidgetState.Phase
import uniffi.libreomi.DeviceStorage
import uniffi.libreomi.Failure
import uniffi.libreomi.FailureKind
import uniffi.libreomi.Source
import uniffi.libreomi.State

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
}
