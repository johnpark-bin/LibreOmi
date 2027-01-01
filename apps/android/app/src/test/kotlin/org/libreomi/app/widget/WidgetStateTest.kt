package org.libreomi.app.widget

import android.content.Intent
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.libreomi.app.resolveExternalRoute
import org.libreomi.app.resolveLaunchStartSource
import org.libreomi.app.device.DeviceLink
import org.libreomi.app.device.DeviceOverview
import org.libreomi.app.session.SessionProblem
import org.libreomi.app.session.shouldNotifyPhoneMicBlocked
import org.libreomi.app.ui.Routes
import org.libreomi.app.widget.WidgetState.Button
import org.libreomi.app.widget.WidgetState.Phase
import uniffi.weft.ActiveJob
import uniffi.weft.DeviceStorage
import uniffi.weft.Failure
import uniffi.weft.FailureKind
import uniffi.weft.QueueProgress
import uniffi.weft.Source
import uniffi.weft.StageProgress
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
        val forbidden = listOf(
            "transcript",
            "segment",
            "title",
            "summary",
            "calendar",
            "devicename",
            "deviceid",
            "address",
            "target",
            "apikey",
            "token",
            "secret",
            "password",
        )
        for (cls in listOf(WidgetState::class.java, WidgetQueueState::class.java)) {
            val fieldNames = cls.declaredFields.map { it.name.lowercase() }.toSet()
            for (name in forbidden) {
                assertEquals("${cls.simpleName} forbidden field $name found", false, fieldNames.any { it.contains(name) })
            }
        }
    }

    private fun stage(completed: UInt = 0u, active: UInt = 0u, queued: UInt = 0u, held: UInt = 0u) =
        StageProgress(completed, active, queued, held)

    @Test
    fun widgetQueueStateMapsActiveQueuedHeldProgressAndEta() {
        val active = QueueProgress(
            completed = 2u,
            active = 1u,
            queued = 3u,
            held = 2u,
            progress = 0.429f,
            etaMs = 250L,
            transcribe = stage(completed = 2u, active = 1u, queued = 3u, held = 2u),
            summarize = stage(),
            note = stage(),
            activeJobs = listOf(ActiveJob("j1", "transcribe", "secret-recording-id", 1_000L, 0.5f, 60_000L)),
        )
        val mapped = widgetQueueState(active)
        assertEquals(
            WidgetQueueState(completed = 2, active = 1, queued = 3, held = 2, progressPct = 42, etaSeconds = 1L),
            mapped,
        )
        val st = widgetState(
            session = null,
            source = null,
            problem = null,
            paused = false,
            overview = DeviceOverview(DeviceLink.CONNECTED, battery = 75),
            held = 0,
            hasDevice = true,
            allowed = true,
            queue = mapped,
        )
        assertEquals(1, st.active)
        assertEquals(3, st.queued)
        assertEquals(2, st.held)
        assertEquals(2, st.completed)
        assertEquals(42, st.progressPct)
        assertEquals(1L, st.etaSeconds)
        assertEquals(true, st.hasActiveQueue)
        assertEquals(true, st.hasQueueActivity)

        val noSignal = active.copy(
            completed = 0u,
            progress = 0.0f,
            etaMs = null,
            activeJobs = listOf(ActiveJob("j1", "transcribe", "r1", 1_000L, null, 60_000L)),
        )
        assertNull(widgetQueueState(noSignal).progressPct)
        assertNull(widgetQueueState(noSignal).etaSeconds)

        val heldOnly = QueueProgress(
            completed = 4u,
            active = 0u,
            queued = 0u,
            held = 3u,
            progress = 0.8f,
            etaMs = 5_000L,
            transcribe = stage(held = 3u),
            summarize = stage(),
            note = stage(),
            activeJobs = emptyList(),
        )
        assertEquals(WidgetQueueState(held = 3), widgetQueueState(heldOnly))
    }

    @Test
    fun statusWidgetPrioritizesQueueSummaryOnSingleLine() {
        val withQueueAndBacklog = WidgetState(
            phase = Phase.IDLE,
            hasDevice = true,
            connected = true,
            battery = 80,
            backlogSeconds = 120,
            active = 1,
            queued = 2,
            held = 0,
            button = Button.TURN_ON,
        )
        assertEquals(listOf(StatusLine.QUEUE), statusWidgetLines(withQueueAndBacklog, maxLines = 1))
        assertEquals(listOf(StatusLine.QUEUE, StatusLine.BACKLOG), statusWidgetLines(withQueueAndBacklog, maxLines = 2))
        assertEquals(listOf(StatusLine.QUEUE, StatusLine.BACKLOG, StatusLine.DEVICE), statusWidgetLines(withQueueAndBacklog, maxLines = 3))

        val heldOnly = withQueueAndBacklog.copy(active = 0, queued = 0, held = 1)
        assertEquals(listOf(StatusLine.QUEUE), statusWidgetLines(heldOnly, maxLines = 1))

        val idleWithBacklog = withQueueAndBacklog.copy(active = 0, queued = 0, held = 0)
        assertEquals(listOf(StatusLine.BACKLOG), statusWidgetLines(idleWithBacklog, maxLines = 1))

        val idleEmpty = idleWithBacklog.copy(backlogSeconds = null)
        assertEquals(listOf(StatusLine.DEVICE), statusWidgetLines(idleEmpty, maxLines = 1))
    }

    @Test
    fun externalRouteAllowlistIncludesQueueOnlyWithLiveAndSdCard() {
        assertEquals(Routes.LIVE, resolveExternalRoute(Routes.LIVE))
        assertEquals(Routes.SD_CARD, resolveExternalRoute(Routes.SD_CARD))
        assertEquals(Routes.QUEUE, resolveExternalRoute(Routes.QUEUE))
        assertNull(resolveExternalRoute(Routes.SETTINGS))
        assertNull(resolveExternalRoute(Routes.CHAT))
        assertNull(resolveExternalRoute("conversation/123"))
        assertNull(resolveExternalRoute(""))
        assertNull(resolveExternalRoute(null))
    }

    @Test
    fun quickRecordLayoutChoosesCompactOrWideByWidth() {
        assertEquals(QuickRecordLayout.COMPACT, quickRecordLayout(60))
        assertEquals(QuickRecordLayout.COMPACT, quickRecordLayout(QUICK_WIDE_DP - 1))
        assertEquals(QuickRecordLayout.WIDE, quickRecordLayout(QUICK_WIDE_DP))
        assertEquals(QuickRecordLayout.WIDE, quickRecordLayout(160))
        assertEquals(false, quickRecordShowCompactSource(60, 1f))
        assertEquals(true, quickRecordShowCompactSource(84, 1f))
        assertEquals(false, quickRecordShowCompactSource(84, 1.5f))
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
