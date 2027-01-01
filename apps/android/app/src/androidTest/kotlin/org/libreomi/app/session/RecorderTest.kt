package org.libreomi.app.session

import android.Manifest
import android.app.ActivityManager
import android.app.Notification
import android.app.NotificationManager
import android.content.Intent
import android.os.Build
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.isActive
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.libreomi.app.App
import org.libreomi.app.R
import org.libreomi.app.demo.DemoActivity
import org.libreomi.app.device.DeviceInfo
import org.libreomi.app.device.DeviceLink
import org.libreomi.app.device.DeviceState
import uniffi.weft.Backend
import uniffi.weft.ButtonAction
import uniffi.weft.Event
import uniffi.weft.Haptic
import uniffi.weft.SecretKey
import uniffi.weft.Source
import uniffi.weft.State

/**
 * 진짜 서비스와 코어, 흉내 낸 기기로 자동 시작과 일시 중지를 본다. 설정을 바꾸고 녹음을 남기므로
 * 에뮬레이터에서만 돌린다. 실행 방법은 docs/11-ui-guide.md §9와 같다.
 */
@RunWith(AndroidJUnit4::class)
class RecorderTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val app = instrumentation.targetContext.applicationContext as App
    private val graph = app.graph
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val device = FakeWearable()
    private lateinit var scenario: ActivityScenario<DemoActivity>
    private lateinit var recorder: Recorder

    private class FakeWearable : Wearable {
        override val state = MutableStateFlow(DeviceState(id = "a", name = "Omi"))
        @Volatile var resumed = 0
        val vibrated = CopyOnWriteArrayList<Haptic>()
        /** 소리를 켜 달라고 할 때마다 부른다. */
        @Volatile var onStream: () -> Unit = {}
        override fun resume() {
            resumed++
        }
        override suspend fun setStreaming(on: Boolean): Boolean {
            if (on) onStream()
            return state.value.link == DeviceLink.CONNECTED
        }
        override suspend fun vibrate(level: Haptic) {
            vibrated += level
        }

        fun set(link: DeviceLink) {
            val info = DeviceInfo("", "", "", "", 247, 21, hasButton = true, hasStorage = true, null, null)
            state.value = DeviceState(link, "a", "Omi", info.takeIf { link == DeviceLink.CONNECTED })
        }
    }

    @Before
    fun prepare() {
        for (permission in buildList {
            add(Manifest.permission.RECORD_AUDIO)
            if (Build.VERSION.SDK_INT >= 31) add(Manifest.permission.BLUETOOTH_CONNECT)
            if (Build.VERSION.SDK_INT >= 33) add(Manifest.permission.POST_NOTIFICATIONS)
        }) instrumentation.uiAutomation.grantRuntimePermission(app.packageName, permission)
        settle(savedDevice = "a")
        scenario = ActivityScenario.launch(Intent(app, DemoActivity::class.java))
        recorder = recorder()
    }

    /** 닿지 않는 서버를 고르면 모델 없이도 세션이 이어진다. */
    private fun settle(savedDevice: String) = runBlocking {
        graph.data.io { setSecret(SecretKey.SERVER_TOKEN, "test") }
        graph.data.updateSettings {
            copy(
                stt = Backend.SERVER, serverUrl = "http://127.0.0.1:9", rationaleShown = true,
                savedDeviceId = savedDevice, recordingPaused = false,
                buttonSingleTap = ButtonAction.ASK, buttonDoubleTap = ButtonAction.SAVE_CONVERSATION,
            )
        }
    }

    private fun recorder() =
        Recorder(app, graph.core, graph.data, device, graph.notifications, MutableStateFlow(true), scope)

    @After
    fun close() {
        if (scope.isActive) {
            runBlocking { recorder.leave(); waitRecording(false) }
            scope.cancel()
        }
        app.getSystemService(NotificationManager::class.java).apply {
            cancel("recording", 0)
            cancel("notice", 0)
        }
        settle(savedDevice = "")
        scenario.close()
    }

    private suspend fun waitRecording(on: Boolean) = withTimeout(20_000) {
        recorder.snapshot.first { (it != null && it.state != State.IDLE) == on }
        while (serviceRunning() != on) delay(50)
    }

    @Suppress("DEPRECATION") // 자기 앱의 서비스는 계속 보인다.
    private fun serviceRunning() = app.getSystemService(ActivityManager::class.java).getRunningServices(50)
        .any { it.service.className == RecordingService::class.java.name && it.foreground }

    /** 시작하지 않는다는 것은 기다려 봐야 안다. */
    private suspend fun assertStaysOff() {
        delay(1_500)
        assertEquals(State.IDLE, recorder.snapshot.value?.state ?: State.IDLE)
        assertFalse(serviceRunning())
    }

    @Test
    fun afterTheUserStopsNothingStartsUntilTheUserTurnsItOn() = runBlocking {
        device.set(DeviceLink.CONNECTED)
        waitRecording(true)
        recorder.stop()
        waitRecording(false)
        assertTrue(recorder.paused.value)
        assertTrue(graph.data.settings.value.recordingPaused)

        device.set(DeviceLink.RECONNECTING)
        delay(200)
        device.set(DeviceLink.CONNECTED)
        assertStaysOff()
        graph.core.onButton(byteArrayOf(1, 0, 0, 0))
        assertStaysOff()
        // 재부팅하면 새 프로세스가 저장된 값으로 시작한다.
        recorder = recorder()
        assertTrue(recorder.paused.value)
        assertStaysOff()

        recorder.switch(true)
        waitRecording(true)
        assertFalse(graph.data.settings.value.recordingPaused)
    }

    @Test
    fun anUnexpectedDropStillRestartsAndLeavingIsNotAPause() = runBlocking {
        device.set(DeviceLink.CONNECTED)
        waitRecording(true)
        device.set(DeviceLink.RECONNECTING)
        withTimeout(20_000) { recorder.snapshot.first { it?.state == State.IDLE } }
        assertTrue("기기를 기다리는 동안 서비스가 남는다", serviceRunning())
        device.set(DeviceLink.CONNECTED)
        waitRecording(true)

        recorder.leave()
        waitRecording(false)
        assertFalse(recorder.paused.value)
    }

    /** 서비스보다 소리를 먼저 켜면 화면이 꺼진 동안 Android가 프로세스를 얼린다. */
    @Test
    fun theServiceIsUpBeforeAudioIsAskedFor() = runBlocking {
        val upFirst = CompletableDeferred<Boolean>()
        device.onStream = { upFirst.complete(serviceRunning()) }
        device.set(DeviceLink.CONNECTED)
        assertTrue(withTimeout(20_000) { upFirst.await() })
        waitRecording(true)
    }

    @Test
    fun disconnectingOnPurposeDoesNotWaitForTheDevice() = runBlocking {
        device.set(DeviceLink.CONNECTED)
        waitRecording(true)
        device.set(DeviceLink.DISCONNECTED)
        waitRecording(false)

        // 기다리던 중에 끊어도 서비스를 내린다.
        device.set(DeviceLink.CONNECTED)
        waitRecording(true)
        device.set(DeviceLink.RECONNECTING)
        withTimeout(20_000) { recorder.snapshot.first { it?.state == State.IDLE } }
        assertTrue(serviceRunning())
        device.set(DeviceLink.DISCONNECTED)
        waitRecording(false)
    }

    @Test
    fun theMicrophoneSendsShortPcmUntilStopped() = runBlocking {
        val chunks = java.util.concurrent.LinkedBlockingQueue<ByteArray>()
        val failed = CompletableDeferred<Unit>()
        val microphone = Microphone(scope) { chunks += it }
        assertTrue(microphone.start { failed.complete(Unit) })
        assertTrue("이미 켜져 있으면 그대로 둔다", microphone.start { failed.complete(Unit) })
        withTimeout(10_000) { while (chunks.size < 5) delay(20) }
        assertTrue(chunks.all { it.size in 2..3_200 && it.size % 2 == 0 })
        microphone.stop()
        delay(500)
        chunks.clear()
        delay(500)
        assertTrue(chunks.isEmpty())
        assertFalse(failed.isCompleted)
        // 멈춘 뒤 다시 켤 수 있다.
        assertTrue(microphone.start {})
        withTimeout(10_000) { while (chunks.isEmpty()) delay(20) }
        microphone.stop()
    }

    @Test
    fun turningOnWithoutALinkHoldsTheServiceAndWaits() = runBlocking {
        recorder.switch(false)
        assertTrue(recorder.paused.value)
        recorder.switch(true)
        assertEquals(1, device.resumed)
        assertTrue(serviceRunning())
        device.set(DeviceLink.CONNECTED)
        waitRecording(true)
    }

    @Test
    fun stoppingThePhoneMicWithoutASavedOmiIsNotAPause() = runBlocking {
        settle(savedDevice = "")
        recorder.start(Source.PHONE_MIC)
        waitRecording(true)
        recorder.stop()
        waitRecording(false)
        assertFalse(recorder.paused.value)
    }

    @Test
    fun toggleRecordingActionPausesAndResumesWithDistinctHaptics() = runBlocking {
        graph.data.updateSettings { copy(buttonSingleTap = ButtonAction.TOGGLE_RECORDING) }
        device.set(DeviceLink.CONNECTED)
        waitRecording(true)

        device.vibrated.clear()
        graph.core.onButton(byteArrayOf(1, 0, 0, 0))
        waitRecording(false)
        assertTrue(recorder.paused.value)
        assertTrue(graph.data.settings.value.recordingPaused)
        withTimeout(10_000) { while (device.vibrated.isEmpty()) delay(20) }
        delay(200)
        assertEquals(listOf(Haptic.LONG), device.vibrated.toList())

        // 일시 중지 중 다시 누르면 일시 중지가 풀리고 녹음이 시작된다(OD-9).
        graph.core.onButton(byteArrayOf(1, 0, 0, 0))
        waitRecording(true)
        assertFalse(recorder.paused.value)
        assertFalse(graph.data.settings.value.recordingPaused)
        withTimeout(10_000) { while (device.vibrated.size < 2) delay(20) }
        delay(200)
        assertEquals(listOf(Haptic.LONG, Haptic.MEDIUM), device.vibrated.toList())
    }

    @Test
    fun toggleRecordingWhenServiceBlockedShowsTapNotificationAndSkipsHaptic() = runBlocking {
        graph.data.updateSettings {
            copy(recordingPaused = true, buttonSingleTap = ButtonAction.TOGGLE_RECORDING)
        }
        // 같은 이벤트를 기존 recorder가 중복 처리하지 않도록 이 시험에서는 차단 대역만 구독한다.
        recorder.leave()
        waitRecording(false)
        scope.cancel()

        val blockedScope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val blocked = Recorder(
            app,
            graph.core,
            graph.data,
            device,
            graph.notifications,
            MutableStateFlow(false),
            blockedScope,
            startService = { false },
        )
        try {
            device.vibrated.clear()
            val manager = app.getSystemService(NotificationManager::class.java)
            manager.cancel("recording", 0)

            // 전역 app.graph.session이 포그라운드에서 실제 마이크를 켜지 않도록 차단 대역에만 직접 전달한다.
            blocked.onEvent(Event.ToggleRecordingRequested)
            withTimeout(10_000) { blocked.problem.first { it == SessionProblem.ServiceBlocked } }
            withTimeout(10_000) {
                while (manager.activeNotifications.none {
                        it.tag == "recording" &&
                            it.notification.extras.getCharSequence(Notification.EXTRA_TITLE)?.toString() ==
                            app.getString(R.string.notify_tap_to_record)
                    }
                ) {
                    delay(50)
                }
            }
            delay(300)
            assertEquals(State.IDLE, blocked.snapshot.value?.state ?: State.IDLE)
            assertFalse(serviceRunning())
            assertTrue("ServiceBlocked에서는 시작 햅틱을 울리지 않는다", device.vibrated.isEmpty())
        } finally {
            blockedScope.cancel()
        }
    }

    @Test
    fun askActionWhilePausedShowsPausedTapAndDoesNotStart() = runBlocking {
        val manager = app.getSystemService(NotificationManager::class.java)
        manager.cancel("notice", 0)
        graph.data.updateSettings { copy(buttonSingleTap = ButtonAction.ASK) }
        device.set(DeviceLink.CONNECTED)
        waitRecording(true)
        recorder.stop()
        waitRecording(false)
        assertTrue(recorder.paused.value)

        graph.core.onButton(byteArrayOf(1, 0, 0, 0))
        withTimeout(10_000) {
            while (manager.activeNotifications.none {
                    it.tag == "notice" &&
                        it.notification.extras.getCharSequence(Notification.EXTRA_TITLE)?.toString() ==
                        app.getString(R.string.notify_paused_tap)
                }
            ) {
                delay(50)
            }
        }
        assertStaysOff()

        // 앞서 막힌 Ask 탭이 ask_on_start를 남기지 않았는지 수동 시작 상태로 확인한다.
        recorder.switch(true)
        waitRecording(true)
        assertFalse(recorder.snapshot.value?.state == State.ASKING)
    }

    @Test
    fun toggleRecordingUsesButtonToggleSourceIndependentlyOfWidgetSource() = runBlocking {
        device.set(DeviceLink.CONNECTED)
        waitRecording(true)
        recorder.stop()
        waitRecording(false)
        assertTrue(recorder.paused.value)

        graph.data.updateSettings {
            copy(
                widgetInputSource = "phone_mic",
                buttonToggleSource = "omi",
                buttonSingleTap = ButtonAction.TOGGLE_RECORDING,
            )
        }
        graph.core.onButton(byteArrayOf(1, 0, 0, 0))
        waitRecording(true)
        assertEquals(Source.OMI, recorder.snapshot.value?.source)
    }

    @Test
    fun toggleRecordingPhoneMicWhenServiceBlockedShowsHighPriorityNotificationAndSkipsMediumHaptic() = runBlocking {
        graph.data.updateSettings {
            copy(
                widgetInputSource = "omi",
                buttonToggleSource = "phone_mic",
                recordingPaused = true,
                buttonSingleTap = ButtonAction.TOGGLE_RECORDING,
            )
        }
        recorder.leave()
        waitRecording(false)
        scope.cancel()

        val blockedScope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val blocked = Recorder(
            app,
            graph.core,
            graph.data,
            device,
            graph.notifications,
            MutableStateFlow(false),
            blockedScope,
            startService = { false },
        )
        try {
            device.vibrated.clear()
            val manager = app.getSystemService(NotificationManager::class.java)
            manager.cancel("recording", 0)

            // 전역 app.graph.session이 포그라운드에서 실제 마이크를 켜지 않도록 차단 대역에만 직접 전달한다.
            blocked.onEvent(Event.ToggleRecordingRequested)
            withTimeout(10_000) { blocked.problem.first { it == SessionProblem.ServiceBlocked } }
            var posted: android.service.notification.StatusBarNotification? = null
            withTimeout(10_000) {
                while (posted == null) {
                    posted = manager.activeNotifications.firstOrNull {
                        it.tag == "recording" &&
                            it.notification.extras.getCharSequence(Notification.EXTRA_TEXT)?.toString() ==
                            app.getString(R.string.notify_tap_to_record_phone_body)
                    }
                    if (posted == null) delay(50)
                }
            }
            val channel = manager.getNotificationChannel(posted!!.notification.channelId)
            assertEquals(NotificationManager.IMPORTANCE_HIGH, channel.importance)
            delay(300)
            assertEquals(State.IDLE, blocked.snapshot.value?.state ?: State.IDLE)
            assertFalse(serviceRunning())
            assertTrue("ServiceBlocked에서는 시작 햅틱을 울리지 않는다", device.vibrated.isEmpty())
        } finally {
            blockedScope.cancel()
        }
    }
}
