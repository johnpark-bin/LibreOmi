package org.libreomi.app.session

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.os.VibrationEffect
import android.os.Vibrator
import android.util.Log
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import org.libreomi.app.AppData
import org.libreomi.app.device.DeviceLink
import org.libreomi.app.device.DeviceState
import org.libreomi.app.platform.AndroidLog
import org.libreomi.app.platform.Notifications
import org.libreomi.app.widget.parseWidgetInputSource
import uniffi.weft.Core
import uniffi.weft.CoreException
import uniffi.weft.Event
import uniffi.weft.Failure
import uniffi.weft.FailureKind
import uniffi.weft.Haptic
import uniffi.weft.SessionSnapshot
import uniffi.weft.Source
import uniffi.weft.State
import uniffi.weft.Topic

/** `Settings.buttonToggleSource` 저장 값. 위젯 기본 입력 소스와 독립이다. */
const val BUTTON_TOGGLE_SOURCE_OMI = "omi"
const val BUTTON_TOGGLE_SOURCE_PHONE_MIC = "phone_mic"

/** `Settings.buttonToggleSource`를 Omi 버튼 녹음 토글 입력 소스로 해석한다. `"phone_mic"`만 휴대폰 마이크이고 나머지는 Omi다. */
fun parseButtonToggleSource(raw: String): Source =
    if (raw.trim().equals(BUTTON_TOGGLE_SOURCE_PHONE_MIC, ignoreCase = true)) Source.PHONE_MIC else Source.OMI

/** Omi 버튼 녹음 토글 입력 소스를 `Settings.buttonToggleSource` 저장 문자열로 바꾼다. */
fun buttonToggleSourceValue(source: Source): String =
    if (source == Source.PHONE_MIC) BUTTON_TOGGLE_SOURCE_PHONE_MIC else BUTTON_TOGGLE_SOURCE_OMI

/** `ToggleRecording` 실행 뒤 햅틱·실패 안내 분기에 쓰는 결과. */
internal enum class ToggleOutcome {
    STARTED,
    STOPPED,
    FAILED,
}

internal fun resolveToggleOutcome(wasRunning: Boolean, problem: SessionProblem?): ToggleOutcome = when {
    wasRunning -> ToggleOutcome.STOPPED
    problem == null -> ToggleOutcome.STARTED
    else -> ToggleOutcome.FAILED
}

/** 녹음이 기기에서 쓰는 것. */
interface Wearable {
    val state: StateFlow<DeviceState>

    /** 저장한 기기를 기다린다. */
    fun resume()

    /** 오디오를 켜고 끈다. 연결이 없으면 false. */
    suspend fun setStreaming(on: Boolean): Boolean
    suspend fun vibrate(level: Haptic)
}

/**
 * 서비스, 입력, 코어의 세션을 함께 켜고 끈다. 사용자 조작, 연결 변화, 코어의 사건을 한 줄로 세워 차례로
 * 처리하므로 시작하는 중에 끊기거나 멈추는 중에 다시 붙어도 순서가 섞이지 않는다.
 */
class Recorder(
    private val context: Context,
    private val core: Core,
    private val data: AppData,
    private val device: Wearable,
    private val notifications: Notifications,
    private val foreground: StateFlow<Boolean>,
    private val scope: CoroutineScope,
    private val startService: suspend (Source) -> Boolean = { RecordingService.start(context, it) },
    private val onSessionEnded: (String) -> Unit = {},
) : SessionController {
    // ponytail: 바뀔 때마다 진행 중인 대화 전체를 읽는다. 긴 대화에서 느리면 코어가 바뀐 조각만 준다.
    override val snapshot: StateFlow<SessionSnapshot?> =
        data.watch(Topic.SESSION) { session() }.stateIn(scope, SharingStarted.Eagerly, null)

    private val currentProblem = MutableStateFlow<SessionProblem?>(null)
    override val problem: StateFlow<SessionProblem?> = currentProblem.asStateFlow()

    // 저장에 실패해도 이 프로세스에서는 꺼진 채로 있는다.
    private val currentPaused = MutableStateFlow(data.settings.value.recordingPaused)
    override val paused: StateFlow<Boolean> = currentPaused.asStateFlow()

    private val inbox = Channel<suspend () -> Unit>(Channel.UNLIMITED)
    private val microphone = Microphone(scope, core::onMicPcm)

    // 아래 값은 inbox의 일만 바꾼다.
    @Volatile private var running: Source? = null
    private var activeConvId: String? = null
    private var link = DeviceLink.DISCONNECTED

    /** 끊긴 기기를 기다리며 서비스를 남겨 두는 동안. */
    private var grace: Job? = null
    private var startWhenVisible = false

    /** 버튼으로 물어 답을 기다리는 질문. 화면에서 물은 것과 가른다. */
    private val spoken = mutableListOf<String>()
    private val testing = Mutex()

    init {
        scope.launch { for (task in inbox) task() }
        scope.launch { data.events.collect(::onEvent) }
        scope.launch { device.state.collect { state -> post { linkChanged(state.link) } } }
        scope.launch { snapshot.collect { snap -> post { observeConversationSplit(snap?.conversationId) } } }
        scope.launch {
            foreground.collect { visible -> if (visible) post { if (startWhenVisible) beginUnlessPaused() } }
        }
    }

    override fun start(source: Source) = post {
        setPaused(false)
        begin(source)
    }

    override fun stop() = post { turnOff() }
    override fun leave() = post { end() }

    override suspend fun switch(on: Boolean, source: Source?) {
        val done = CompletableDeferred<Unit>()
        post {
            try {
                if (on) turnOn(source) else turnOff()
            } finally {
                done.complete(Unit)
            }
        }
        done.await()
    }

    override fun saveNow() {
        scope.launch {
            try {
                data.io { saveNow() }
            } catch (e: CoreException) {
                Log.w(AndroidLog.TAG, "task=session.save result=failed error=${e.javaClass.simpleName}")
            }
        }
    }

    override fun dismissProblem() {
        currentProblem.value = null
    }

    private fun post(task: suspend () -> Unit) {
        inbox.trySend(task)
    }

    // --- 일시 중지 ---

    private suspend fun turnOff() {
        // 저절로 켤 기기가 없으면 멈추는 것으로 끝난다.
        if (data.settings.value.savedDeviceId.isNotEmpty()) setPaused(true)
        end()
    }

    private suspend fun turnOn(source: Source? = null) {
        setPaused(false)
        if (running != null) return
        val target = source ?: parseWidgetInputSource(data.settings.value.widgetInputSource)
        if (target == Source.PHONE_MIC) {
            if (!microphoneAllowed()) return fail(SessionProblem.MicrophonePermission, Source.PHONE_MIC)
            return begin(Source.PHONE_MIC)
        }
        if (device.state.value.link == DeviceLink.CONNECTED || data.settings.value.savedDeviceId.isEmpty()) return begin(Source.OMI)
        // 앱이 뒤에 있으면 서비스가 있어야 기기를 기다릴 수 있다. 막히면 앱이 열릴 때 기다린다.
        currentProblem.value = null
        if (hold(Source.OMI)) waitForDevice()
        device.resume()
    }

    private suspend fun setPaused(on: Boolean) {
        if (currentPaused.value == on) return
        currentPaused.value = on
        try {
            data.updateSettings { copy(recordingPaused = on) }
        } catch (e: CoreException) {
            Log.e(AndroidLog.TAG, "task=session.pause result=failed error=${e.javaClass.simpleName}")
            currentProblem.value = SessionProblem.Storage
        }
        Log.i(AndroidLog.TAG, "task=session.pause result=ok paused=$on")
    }

    // --- 시작과 정지 ---

    /** 기기가 붙거나 버튼을 눌러 시작한다. 사용자가 꺼 두었으면 하지 않는다. */
    private suspend fun beginUnlessPaused() {
        if (!currentPaused.value) begin(Source.OMI)
    }

    private suspend fun begin(source: Source) {
        if (running != null) return
        startWhenVisible = false
        currentProblem.value = null
        notifications.clearRecording()
        // 줄을 서는 동안 바뀌었을 수 있으니 지금 상태를 본다.
        val wearable = device.state.value
        if (source == Source.OMI && wearable.link != DeviceLink.CONNECTED) return fail(SessionProblem.NotConnected)
        if (source == Source.PHONE_MIC && !microphoneAllowed()) return fail(SessionProblem.MicrophonePermission, Source.PHONE_MIC)

        if (!hold(source)) return
        try {
            data.io { start(source, wearable.info?.codec?.toUByte()) }
        } catch (e: CoreException) {
            RecordingService.stop(context)
            return fail(
                when (e) {
                    is CoreException.UnsupportedCodec -> SessionProblem.UnsupportedCodec
                    is CoreException.Storage -> SessionProblem.Storage
                    else -> SessionProblem.Start(Failure(FailureKind.PERMANENT, e.message.orEmpty()))
                },
            )
        }
        running = source
        activeConvId = runCatching { data.io { session() }.conversationId }.getOrNull()?.takeIf { it.isNotBlank() }
        val receiving = if (source == Source.PHONE_MIC) {
            microphone.start(onFailed = { post { microphoneFailed() } })
        } else {
            device.setStreaming(true)
        }
        if (!receiving) {
            end(notifyEnded = false)
            fail(if (source == Source.PHONE_MIC) SessionProblem.MicrophoneFailed else SessionProblem.NotConnected, source)
        }
        Log.i(AndroidLog.TAG, "task=session.start result=${if (receiving) "ok" else "failed"} source=$source")
    }

    /** 소리를 받기 전에 서비스가 떠 있어야 한다. 유예 중인 서비스는 유형이 바뀐다. */
    private suspend fun toggleRecording() {
        if (running != null) {
            scope.launch { vibrate(Haptic.LONG) }
            turnOff()
            return
        }
        // Omi 물리 버튼 토글은 위젯 기본 소스와 분리된 buttonToggleSource를 따른다.
        val target = parseButtonToggleSource(data.settings.value.buttonToggleSource)
        turnOn(target)
        when (resolveToggleOutcome(wasRunning = false, problem = currentProblem.value)) {
            ToggleOutcome.STARTED -> scope.launch { vibrate(Haptic.MEDIUM) }
            ToggleOutcome.FAILED -> vibrateBlocked()
            ToggleOutcome.STOPPED -> Unit
        }
    }

    private suspend fun hold(source: Source): Boolean {
        grace?.cancel()
        grace = null
        if (startService(source)) return true
        RecordingService.stop(context)
        currentProblem.value = SessionProblem.ServiceBlocked
        // 서비스 없이 시작하면 Android가 곧 프로세스를 얼려 녹음하는 것처럼만 보인다.
        startWhenVisible = source == Source.OMI
        if (!foreground.value) notifications.tapToRecord(source)
        return false
    }

    /** 떠 있는 서비스를 남겨 둔 채 기기를 기다린다. */
    private fun waitForDevice() {
        notifications.updateSession(
            notifications.session(Source.OMI, waitingForDevice = true, since = System.currentTimeMillis()),
        )
        grace = scope.launch {
            delay(GRACE_MS)
            post { if (running == null && grace != null) stopService() }
        }
    }

    /** 자동 침묵 분할(`SILENCE_MS`)이나 `saveNow()`로 활성 대화가 바뀔 때 앞 대화도 재화자구분한다. */
    private fun observeConversationSplit(nextRaw: String?) {
        if (running == null) {
            activeConvId = null
            return
        }
        val next = nextRaw?.takeIf { it.isNotBlank() } ?: return
        val prev = activeConvId
        if (prev != null && prev != next) {
            onSessionEnded(prev)
        }
        activeConvId = next
    }

    /** [keepService]면 끊긴 기기를 기다리며 서비스를 남긴다. */
    private suspend fun end(keepService: Boolean = false, notifyEnded: Boolean = true) {
        startWhenVisible = false
        val source = running
        if (source != null) {
            val endedConvId = runCatching { data.io { session() }.conversationId }.getOrNull()
                ?.takeIf { it.isNotBlank() }
                ?: activeConvId
                ?: snapshot.value?.conversationId?.takeIf { it.isNotBlank() }
            closeInput(source)
            core.stop()
            // 마지막 조각이 저장될 때까지 프로세스를 붙들어 둔다. 코어는 10초 안에 끝낸다.
            withTimeoutOrNull(STOP_MS) { snapshot.first { it == null || it.state == State.IDLE } }
            running = null
            activeConvId = null
            Log.i(AndroidLog.TAG, "task=session.stop result=ok source=$source waiting=$keepService")
            // `CONNECTED -> RECONNECTING`(`keepService = true`)에서도 코어 세션은 저장·종료되므로 재화자구분을 빠뜨리지 않는다.
            if (notifyEnded && endedConvId != null) {
                onSessionEnded(endedConvId)
            }
        }
        if (!keepService) stopService()
    }

    private suspend fun closeInput(source: Source) {
        if (source == Source.PHONE_MIC) microphone.stop() else device.setStreaming(false)
    }

    private fun stopService() {
        grace?.cancel()
        grace = null
        RecordingService.stop(context)
    }

    /** 보이지 않을 때의 실패는 알림으로도 말한다. 버튼을 누른 사람은 화면을 보고 있지 않다. */
    private fun fail(problem: SessionProblem, source: Source? = null) {
        currentProblem.value = problem
        if (!foreground.value) notifications.recordingFailed(source)
    }

    private suspend fun microphoneFailed() {
        if (running != Source.PHONE_MIC) return
        end()
        fail(SessionProblem.MicrophoneFailed, Source.PHONE_MIC)
    }

    // --- 연결 ---

    private suspend fun linkChanged(next: DeviceLink) {
        val last = link
        link = next
        when {
            next == last -> Unit
            next == DeviceLink.CONNECTED -> beginUnlessPaused()
            last == DeviceLink.CONNECTED && running == Source.OMI -> {
                val returning = next == DeviceLink.RECONNECTING
                if (returning) waitForDevice()
                end(keepService = returning)
            }
            // 기다리던 기기를 사용자가 끊었다.
            next == DeviceLink.DISCONNECTED && running == null -> stopService()
        }
    }

    // --- 코어의 사건 ---

    internal fun onEvent(event: Event) {
        when (event) {
            is Event.Haptic -> scope.launch { vibrate(event.level) }
            is Event.Notice -> notifications.notice(event.notice)
            is Event.StartRequested -> post { if (currentPaused.value) notifications.pausedTap() else begin(Source.OMI) }
            is Event.ToggleRecordingRequested -> post { toggleRecording() }
            is Event.StartFailed -> post { startFailed(event.failure) }
            is Event.TranscriberFailed -> currentProblem.value = SessionProblem.Transcriber(event.failure)
            is Event.StorageFailed -> {
                currentProblem.value = SessionProblem.Storage
                if (!foreground.value) notifications.storageFailed()
            }
            is Event.Thinking -> {
                spoken += event.question
                if (data.settings.value.notifyProcessing) notifications.thinking(event.question)
            }
            is Event.Answer -> if (spoken.remove(event.question) || !foreground.value) {
                notifications.answer(event.question, event.answer)
            }
            is Event.AnswerFailed -> if (spoken.removeFirstOrNull() != null || !foreground.value) {
                notifications.answerFailed()
            }
            else -> Unit
        }
    }

    private suspend fun startFailed(failure: Failure) {
        val source = running ?: return
        // 앞 세션의 늦은 소식이면 지금 세션을 건드리지 않는다.
        if (data.io { session() }.state != State.IDLE) return
        closeInput(source)
        running = null
        stopService()
        fail(SessionProblem.Start(failure))
    }

    private suspend fun vibrate(level: Haptic) {
        val duration = when (level) {
            Haptic.SHORT -> 20L
            Haptic.MEDIUM -> 50L
            Haptic.LONG -> 500L
        }
        context.getSystemService(Vibrator::class.java)
            ?.vibrate(VibrationEffect.createOneShot(duration, VibrationEffect.DEFAULT_AMPLITUDE))
        device.vibrate(level)
    }

    /**
     * 백그라운드 OS 제약 등으로 버튼 녹음 시작에 실패했을 때 시작(`Haptic.MEDIUM`)이나 기기 햅틱을 울리지 않고,
     * 휴대폰에만 짧은 2회 진동으로 실패를 구분한다.
     */
    private fun vibrateBlocked() {
        val vibrator = context.getSystemService(Vibrator::class.java) ?: return
        if (!vibrator.hasVibrator()) return
        try {
            vibrator.vibrate(VibrationEffect.createWaveform(longArrayOf(0L, 40L, 60L, 40L), -1))
        } catch (_: RuntimeException) {
            // 진동 서비스가 일시적으로 막힌 기기에서도 녹음 실패 처리를 깨뜨리지 않는다.
        }
    }

    // --- 오디오 시험 ---

    override suspend fun recordTest(source: Source, seconds: Int): ByteArray? = testing.withLock {
        val active = running
        if (active != null && active != source) return null
        if (source == Source.PHONE_MIC && !microphoneAllowed()) return null
        val failed = CompletableDeferred<Unit>()
        var wav: ByteArray? = null
        core.audioTestStart(source)
        try {
            val receiving = active == source ||
                if (source == Source.PHONE_MIC) microphone.start { failed.complete(Unit) } else device.setStreaming(true)
            if (receiving) withTimeoutOrNull(seconds.coerceIn(1, 30) * 1_000L) { failed.await() }
        } finally {
            // 시험하는 동안 세션이 시작됐으면 입력은 세션의 것이다.
            post { if (running != source) closeInput(source) }
            // 화면을 떠나 취소돼도 시험은 끝낸다. 남겨 두면 코어가 세션의 소리도 전사하지 않는다.
            withContext(NonCancellable) {
                wav = try {
                    data.io { audioTestStop() }
                } catch (_: CoreException) {
                    null
                }
            }
        }
        wav?.takeIf { it.size > WAV_HEADER }
    }

    private fun microphoneAllowed() =
        context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED

    private companion object {
        const val GRACE_MS = 5 * 60_000L
        const val STOP_MS = 12_000L
        const val WAV_HEADER = 44
    }
}
