package org.libreomi.app.inference

import android.util.Log
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.withContext
import org.libreomi.app.platform.AndroidLog
import uniffi.weft.CancelHandle
import uniffi.weft.Core
import uniffi.weft.CoreException
import uniffi.weft.PostDiarizer
import uniffi.weft.Segment
import uniffi.weft.Settings
import uniffi.weft.SpeakerTurn
import uniffi.weft.mapTurnsToWallMs

/** 대화 재화자구분(`화자 다시 구분`·세션 종료 자동 실행) 최종 결과. */
sealed interface RediarizeOutcome {
    data class Done(val speakerCount: Int, val changedSegments: Int) : RediarizeOutcome
    data object Disabled : RediarizeOutcome
    data object NotInstalled : RediarizeOutcome
    data class UnsupportedAudio(val reason: String) : RediarizeOutcome
    data object EmptyAudio : RediarizeOutcome
    data object Busy : RediarizeOutcome
    data class Failed(val reason: String) : RediarizeOutcome
}

/**
 * Android 전 경로의 공용 화자 구분 단일 직렬 실행기.
 * - 배치 전사(`TinyASR`, `SD 카드`, 스풀 폴백)의 코어 FFI `PostDiarizer` 콜백을 처리한다.
 * - 실시간 녹음 종료 후 보관 WAV 전체 재화자구분 및 대화 상세 수동 `화자 다시 구분`을 직렬화한다.
 * - 실제 네이티브 `OfflineSpeakerDiarization` 상호 배제는 `SherpaDiarizer.processLock`이 전담한다.
 */
internal class DiarizationCoordinator(
    private val settingsProvider: () -> Settings?,
    private val hasModels: (Settings) -> Boolean,
    private val runner: (File, String, Settings?) -> DiarizeWavResult,
    private val loadConversation: (String) -> uniffi.weft.Conversation?,
    private val loadRetainedAudio: (String) -> uniffi.weft.RetainedAudioInfo?,
    private val applyTurns: (String, List<SpeakerTurn>) -> Int,
) : PostDiarizer {
    constructor(core: Core, inference: LocalInference, settingsProvider: () -> Settings?) : this(
        settingsProvider = settingsProvider,
        hasModels = inference::hasDiarizationModels,
        runner = inference::diarizeWavTurns,
        loadConversation = core::conversation,
        loadRetainedAudio = core::retainedAudioInfo,
        applyTurns = { cid, turns -> core.applySpeakerTurns(cid, turns).toInt() },
    )

    private val _activeConversationId = MutableStateFlow<String?>(null)
    val activeConversationId: StateFlow<String?> = _activeConversationId.asStateFlow()

    override fun isReady(modelId: String): Boolean {
        val settings = settingsProvider() ?: return false
        val effectiveModelId = modelId.ifBlank { settings.onDeviceSttModel }
        return shouldDiarizeOnDevice(settings, effectiveModelId) && hasModels(settings)
    }

    override fun diarize(
        wavPath: String,
        modelId: String,
        segments: List<Segment>,
        cancel: CancelHandle,
    ): List<SpeakerTurn> {
        if (segments.isEmpty() || cancel.isCancelled()) return emptyList()
        val settings = settingsProvider() ?: return emptyList()
        val effectiveModelId = modelId.ifBlank { settings.onDeviceSttModel }
        if (!shouldDiarizeOnDevice(settings, effectiveModelId)) return emptyList()
        if (cancel.isCancelled()) return emptyList()
        return when (val res = runner(File(wavPath), effectiveModelId, settings)) {
            is DiarizeWavResult.Turns -> {
                if (cancel.isCancelled()) emptyList() else res.turns
            }
            DiarizeWavResult.Disabled,
            DiarizeWavResult.NotInstalled,
            DiarizeWavResult.EmptyAudio,
            -> emptyList()
            DiarizeWavResult.Busy -> {
                Log.w(AndroidLog.TAG, "task=diarize.batch result=skipped_busy")
                emptyList()
            }
            is DiarizeWavResult.UnsupportedAudio -> {
                Log.w(AndroidLog.TAG, "task=diarize.batch result=unsupported reason=${res.reason}")
                emptyList()
            }
            is DiarizeWavResult.Failed -> {
                Log.w(AndroidLog.TAG, "task=diarize.batch result=failed reason=${res.reason}")
                emptyList()
            }
        }
    }

    /** 실시간 녹음 종료 직후 보관된 16 kHz 모노 PCM16 WAV 전체로 대화를 재화자구분한다. */
    suspend fun rediarizeAfterSession(conversationId: String): RediarizeOutcome {
        if (conversationId.isBlank()) return RediarizeOutcome.UnsupportedAudio("missing conversation")
        val settings = settingsProvider() ?: return RediarizeOutcome.Disabled
        if (!shouldDiarizeOnDevice(settings, settings.onDeviceSttModel)) {
            return RediarizeOutcome.Disabled
        }
        if (!hasModels(settings)) {
            return RediarizeOutcome.NotInstalled
        }
        // `core.stop()` 직후 저장·보관 원음 연결이 반영될 때까지 짧게 대기한다.
        var ready = false
        for (attempt in 0 until 20) {
            val hasBoth = withContext(Dispatchers.IO) {
                try {
                    loadConversation(conversationId) != null && loadRetainedAudio(conversationId) != null
                } catch (_: CoreException) {
                    false
                }
            }
            if (hasBoth) {
                ready = true
                break
            }
            delay(150L)
        }
        if (!ready) return RediarizeOutcome.UnsupportedAudio("no retained wav")
        val outcome = rediarizeConversation(conversationId, isManual = false)
        when (outcome) {
            is RediarizeOutcome.Done -> Log.i(
                AndroidLog.TAG,
                "task=diarize.live_end result=ok conv=$conversationId speakers=${outcome.speakerCount} changed=${outcome.changedSegments}",
            )
            RediarizeOutcome.Disabled,
            RediarizeOutcome.NotInstalled,
            RediarizeOutcome.EmptyAudio,
            -> Unit
            RediarizeOutcome.Busy -> Log.w(AndroidLog.TAG, "task=diarize.live_end result=skipped_busy conv=$conversationId")
            is RediarizeOutcome.UnsupportedAudio -> Log.w(AndroidLog.TAG, "task=diarize.live_end result=unsupported conv=$conversationId reason=${outcome.reason}")
            is RediarizeOutcome.Failed -> Log.w(AndroidLog.TAG, "task=diarize.live_end result=failed conv=$conversationId reason=${outcome.reason}")
        }
        return outcome
    }

    /** 저장된 대화의 보관 WAV 원음으로 화자 구분을 실행하고 결과를 코어에 원자적 반영한다. */
    suspend fun rediarizeConversation(
        conversationId: String,
        isManual: Boolean = true,
    ): RediarizeOutcome = withContext(Dispatchers.IO) {
        val settings = settingsProvider() ?: return@withContext RediarizeOutcome.Disabled
        val modelId = settings.onDeviceSttModel
        if (!isManual && !shouldDiarizeOnDevice(settings, modelId)) {
            return@withContext RediarizeOutcome.Disabled
        }
        if (!_activeConversationId.compareAndSet(null, conversationId)) {
            return@withContext RediarizeOutcome.Busy
        }
        try {
            val conv = try {
                loadConversation(conversationId)
            } catch (e: CoreException) {
                return@withContext RediarizeOutcome.Failed(e.javaClass.simpleName)
            } ?: return@withContext RediarizeOutcome.UnsupportedAudio("missing conversation")
            if (conv.segments.none { !it.isUser && it.startAt != null && it.endAt != null }) {
                return@withContext RediarizeOutcome.UnsupportedAudio("no absolute timestamps")
            }
            val info = try {
                loadRetainedAudio(conversationId)
            } catch (e: CoreException) {
                return@withContext RediarizeOutcome.Failed(e.javaClass.simpleName)
            } ?: return@withContext RediarizeOutcome.UnsupportedAudio("no retained wav")
            val wavFile = File(info.path)
            if (!wavFile.isFile || !wavFile.extension.equals("wav", ignoreCase = true)) {
                return@withContext RediarizeOutcome.UnsupportedAudio("only 16kHz mono PCM16 WAV is supported")
            }
            // 수동 `화자 다시 구분`은 macOS와 동일하게 자동 구분 설정이 꺼져 있어도 1회 실행을 허용한다.
            val effectiveSettings = if (isManual && !settings.diarizationEnabled) {
                settings.copy(diarizationEnabled = true)
            } else {
                settings
            }
            val turns = when (val res = runner(wavFile, modelId, effectiveSettings)) {
                is DiarizeWavResult.Turns -> res.turns
                DiarizeWavResult.Disabled -> return@withContext RediarizeOutcome.Disabled
                DiarizeWavResult.NotInstalled -> return@withContext RediarizeOutcome.NotInstalled
                is DiarizeWavResult.UnsupportedAudio -> return@withContext RediarizeOutcome.UnsupportedAudio(res.reason)
                DiarizeWavResult.EmptyAudio -> return@withContext RediarizeOutcome.EmptyAudio
                DiarizeWavResult.Busy -> return@withContext RediarizeOutcome.Busy
                is DiarizeWavResult.Failed -> return@withContext RediarizeOutcome.Failed(res.reason)
            }
            val originMs = info.startedAtMs ?: conv.createdAt
            val wallTurns = mapTurnsToWallMs(turns, info.anchors, originMs)
            if (wallTurns.isEmpty()) return@withContext RediarizeOutcome.EmptyAudio
            val speakerCount = wallTurns.map { it.speakerId }.distinct().size
            val changed = try {
                applyTurns(conversationId, wallTurns)
            } catch (e: CoreException) {
                return@withContext RediarizeOutcome.Failed(e.javaClass.simpleName)
            }
            RediarizeOutcome.Done(speakerCount = speakerCount, changedSegments = changed)
        } finally {
            _activeConversationId.value = null
        }
    }
}
