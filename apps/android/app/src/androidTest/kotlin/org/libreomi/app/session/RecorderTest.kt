package org.libreomi.app.session

import android.Manifest
import android.app.ActivityManager
import android.content.Intent
import android.os.Build
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.first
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
import org.libreomi.app.demo.DemoActivity
import org.libreomi.app.device.DeviceInfo
import org.libreomi.app.device.DeviceLink
import org.libreomi.app.device.DeviceState
import uniffi.libreomi.Backend
import uniffi.libreomi.Haptic
import uniffi.libreomi.SecretKey
import uniffi.libreomi.Source
import uniffi.libreomi.State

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
        /** 소리를 켜 달라고 할 때마다 부른다. */
        @Volatile var onStream: () -> Unit = {}
        override fun resume() {
            resumed++
        }
        override suspend fun setStreaming(on: Boolean): Boolean {
            if (on) onStream()
            return state.value.link == DeviceLink.CONNECTED
        }
        override suspend fun vibrate(level: Haptic) = Unit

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
            )
        }
    }

    private fun recorder() =
        Recorder(app, graph.core, graph.data, device, graph.notifications, MutableStateFlow(true), scope)

    @After
    fun close() {
        runBlocking { recorder.leave(); waitRecording(false) }
        scope.cancel()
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
}
