package org.libreomi.app.inference

import android.app.ActivityManager
import android.content.Context
import com.google.ai.edge.litertlm.Engine
import com.google.ai.edge.litertlm.LiteRtLmJniException
import com.k2fsa.sherpa.onnx.OfflineRecognizer
import com.k2fsa.sherpa.onnx.OnlineRecognizer
import java.io.File
import java.util.concurrent.TimeUnit
import java.util.concurrent.locks.ReentrantLock
import kotlinx.coroutines.CoroutineScope
import uniffi.weft.CancelHandle
import uniffi.weft.InferenceFailure
import uniffi.weft.LocalLlmReply
import uniffi.weft.LocalLlmRequest
import uniffi.weft.OnDevice
import uniffi.weft.Segment
import uniffi.weft.Settings
import uniffi.weft.SttSinkHandle
import uniffi.weft.SttSinkHandleInterface
import uniffi.weft.SttStream

/** 온라인·오프라인 인식기를 하나의 유휴 풀에서 관리해 전환 시 동시에 메모리에 남지 않게 한다. */
private sealed interface PooledRecognizer : AutoCloseable {
    class Online(val recognizer: OnlineRecognizer) : PooledRecognizer {
        override fun close() = recognizer.release()
    }

    class Offline(val recognizer: OfflineRecognizer) : PooledRecognizer {
        override fun close() = recognizer.release()
    }
}

/**
 * 발화 종료 시 공용 화자 구분을 자동 호출하기 위한 경량 `SpeechEngine` 래퍼.
 * 화자 구분이 비활성이거나 모델 미설치면 래퍼를 씌우지 않아 추가 버퍼를 할당하지 않는다.
 */
internal class DiarizingSpeechEngine(
    private val delegate: SpeechEngine,
    private val maxBufferSamples: Int = UtteranceBuffer.MAX_BUFFER_SAMPLES,
    private val onDiarize: (audio: FloatArray, text: String) -> Unit,
) : SpeechEngine {
    private val buffer = UtteranceBuffer(maxBufferSamples)

    override fun isSpeech(window: FloatArray): Boolean = delegate.isSpeech(window)

    override fun accept(samples: FloatArray): String {
        buffer.append(samples)
        return delegate.accept(samples)
    }

    override fun endUtterance(): String {
        val text = delegate.endUtterance()
        val audio = buffer.drain()
        if (text.isNotBlank() && audio.isNotEmpty()) {
            onDiarize(audio, text)
        }
        return text
    }

    override fun resetSpeech() {
        buffer.clear()
        delegate.resetSpeech()
    }

    override fun close() {
        buffer.clear()
        delegate.close()
    }
}

/** 전사는 sherpa-onnx(온라인·오프라인), 화자 구분은 pyannote+임베딩, LLM은 LiteRT-LM. 모델은 처음 쓸 때 올리고 쉬면 내린다. */
class LocalInference internal constructor(
    private val root: File,
    private val freeMemory: () -> Long,
    scope: CoroutineScope,
    settingsProvider: () -> Settings? = { null },
    private val diarizer: SherpaDiarizer = SherpaDiarizer(root, freeMemory, scope),
) : OnDevice {
    constructor(context: Context, scope: CoroutineScope) : this(
        modelRoot(context),
        { freeMemory(context) },
        scope,
    )

    @Volatile
    internal var runtimeSettings: () -> Settings? = settingsProvider

    private val recognizers = KeyedIdlePool<SttPoolKey, PooledRecognizer>(scope, IDLE_MS, PooledRecognizer::close)
    private val engines = IdlePool(scope, IDLE_MS, ::loadLlm, Engine::close)

    /** 엔진 하나는 한 번에 한 대화만 처리한다. */
    private val llmTurn = ReentrantLock()

    override fun openStt(model: String, language: String, sink: SttSinkHandle): SttStream =
        openStt(model, language, sink as SttSinkHandleInterface)

    internal fun openStt(model: String, language: String, sink: SttSinkHandleInterface): SttStream = guarded("stt") {
        val settings = runtimeSettings()
        val chosen = resolveSttModel(model, settings)
        val dir = dirOf(chosen)
        val key = sttPoolKey(chosen, language, settings = settings)
        val lease = recognizers.acquire(key) { loadRecognizer(key, chosen) }
        val maxUtteranceSamples = if (chosen.sttEngine == SttEngine.OFFLINE_QWEN3_ASR) {
            key.chunkSeconds * SpeechStream.RATE
        } else {
            SpeechStream.MAX_UTTERANCE
        }
        val baseEngine: SpeechEngine = try {
            when (val pooled = lease.value) {
                is PooledRecognizer.Online -> SherpaSpeech(pooled.recognizer, dir, language, lease::close)
                is PooledRecognizer.Offline -> OfflineSherpaSpeech(
                    recognizer = pooled.recognizer,
                    dir = dir,
                    release = lease::close,
                    maxSpeechSeconds = key.chunkSeconds.toFloat(),
                    languageHint = if (chosen.sttEngine == SttEngine.OFFLINE_QWEN3_ASR) key.language else "",
                )
            }
        } catch (e: Throwable) {
            lease.close()
            throw e
        }
        val shouldAutoDiarize = shouldDiarizeOnDevice(settings, chosen.id) &&
            settings != null &&
            resolveDiarizationModelPaths(root, settings.diarizationEmbeddingModel) != null
        val engine: SpeechEngine = if (shouldAutoDiarize) {
            DiarizingSpeechEngine(
                delegate = baseEngine,
                maxBufferSamples = maxUtteranceSamples + 2 * SpeechStream.RATE,
            ) { audio, text ->
                // 발화 단위 자동 화자 구분 배선. 실패·OOM 시에도 전사 텍스트는 보존한다.
                runCatching {
                    val seg = Segment(
                        text = text,
                        speakerId = 0L,
                        start = 0.0,
                        end = audio.size.toDouble() / SpeechStream.RATE,
                        isUser = false,
                        startAt = null,
                        endAt = null,
                        rawText = null,
                        userEdited = false,
                    )
                    diarizer.diarize(audio, listOf(seg), chosen.id, settings)
                }.onFailure { err ->
                    if (err is OutOfMemoryError || "out of memory" in err.message.orEmpty()) {
                        releaseAllPools()
                    }
                }
            }
        } else {
            baseEngine
        }
        startSpeechStream(
            engine = engine,
            sink = sink,
            maxUtteranceSamples = maxUtteranceSamples,
            onOutOfMemory = ::releaseAllPools,
        )
    }

    /**
     * 파일 전사/대화 완료 후 전체 오디오에 공용 화자 구분을 실행해 `speakerId`가 매핑된 목록을 반환한다.
     * 정책상 비활성이거나 화자 구분 모델이 미설치면 오류 없이 원본 `segments`를 반환한다.
     */
    internal fun diarizeSegments(
        modelId: String,
        audio: FloatArray,
        segments: List<Segment>,
        settings: Settings? = runtimeSettings(),
        startedAtMs: Long? = null,
    ): List<Segment> = diarizer.diarize(
        audio = audio,
        segments = segments,
        modelId = modelId,
        settings = settings,
        startedAtMs = startedAtMs,
    )

    override fun complete(model: String, request: LocalLlmRequest, cancel: CancelHandle): LocalLlmReply =
        LocalLlmReply(complete(model, request, cancel::isCancelled))

    /** 취소되면 빈 답을 돌려준다. 코어는 답을 받은 뒤 취소를 다시 본다. */
    internal fun complete(model: String, request: LocalLlmRequest, cancelled: () -> Boolean): String = guarded("llm") {
        val chosen = pick(ModelKind.LLM, model)
        while (!llmTurn.tryLock(50, TimeUnit.MILLISECONDS)) if (cancelled()) return ""
        try {
            engines.acquire(chosen).use { generate(it.value, request, cancelled) }.orEmpty()
        } finally {
            llmTurn.unlock()
        }
    }

    override fun maxInputChars(model: String) = MAX_INPUT_CHARS.toUInt()

    override fun hasLlm(model: String) = find(ModelKind.LLM, model) != null

    /** OOM 등 메모리 압박 시 유휴 풀을 즉시 모두 비워 앱 강제 종료를 방지한다. */
    internal fun releaseAllPools() {
        recognizers.clear()
        engines.clear()
        diarizer.clear()
    }

    /** Nemotron 지연 옵션(160/320/560/1120ms)과 기존 560ms ID 하위 호환을 함께 해석한다. */
    private fun resolveSttModel(id: String, settings: Settings?): CatalogModel {
        val effectiveId = if (id == NEMOTRON_MODEL_ID && settings != null) {
            val variantId = nemotronModelIdForLatency(settings.modelOptions.nemotron.latencyMs.toInt())
            find(ModelKind.STT, variantId)?.id ?: id
        } else {
            id
        }
        return pick(ModelKind.STT, effectiveId)
    }

    /** 고른 모델. 고르지 않았거나 모르는 이름이면 기본 모델, 그것도 없으면 받아 둔 모델이다. */
    private fun find(kind: ModelKind, id: String): CatalogModel? {
        val known = CATALOG.filter { it.kind == kind }
        val chosen = known.find { it.id == id }
        val candidates = if (chosen != null) listOf(chosen) else known.sortedByDescending { it.recommended }
        return candidates.find { it.installedIn(root) != null }
    }

    private fun pick(kind: ModelKind, id: String) = find(kind, id) ?: throw InferenceFailure.ModelMissing()
    private fun dirOf(model: CatalogModel) = model.installedIn(root) ?: throw InferenceFailure.ModelMissing()

    private fun loadRecognizer(key: SttPoolKey, model: CatalogModel): PooledRecognizer {
        val dir = dirOf(model)
        if (!fragileFilesIntact(dir, model)) throw InferenceFailure.Permanent("stt: model is damaged")
        needMemory(model.memoryBytes)
        return when (speechBackendKindFor(model)) {
            SpeechBackendKind.ONLINE_STREAMING -> PooledRecognizer.Online(openRecognizer(dir, key.threads))
            SpeechBackendKind.OFFLINE_UTTERANCE ->
                PooledRecognizer.Offline(openOfflineRecognizer(model, dir, key))
        }
    }

    private fun loadLlm(model: CatalogModel) = openLlm(model, dirOf(model), ::needMemory)

    private fun needMemory(bytes: Long) {
        if (freeMemory() < bytes) throw InferenceFailure.Retryable("not enough memory")
    }

    /** 예외의 내용에는 대화가 섞일 수 있어 종류만 남긴다. */
    private inline fun <T> guarded(what: String, block: () -> T): T = try {
        block()
    } catch (e: InferenceFailure) {
        throw e
    } catch (_: OutOfMemoryError) {
        releaseAllPools()
        throw InferenceFailure.Retryable("$what: out of memory")
    } catch (e: LiteRtLmJniException) {
        val code = Regex("Status Code: \\d+").find(e.message.orEmpty())?.value
        // 상태 코드가 없는 것은 모델을 열지 못한 것이다. 다시 해도 같다.
        if (code == null) throw InferenceFailure.Permanent("$what: cannot open the model")
        throw InferenceFailure.Retryable("$what: $code")
    } catch (e: Exception) {
        // C++의 `bad_alloc`도 평범한 예외로 온다.
        if ("alloc" in e.message.orEmpty()) {
            releaseAllPools()
            throw InferenceFailure.Retryable("$what: out of memory")
        }
        throw InferenceFailure.Permanent("$what: cannot open the model (${e.javaClass.simpleName})")
    } catch (e: LinkageError) {
        releaseAllPools()
        throw InferenceFailure.Permanent("$what: ${e.javaClass.simpleName}")
    }

    private companion object {
        /** 대화가 끝나고 요약과 질문이 이어지는 동안은 다시 읽지 않는다. */
        const val IDLE_MS = 60_000L

        fun freeMemory(context: Context): Long {
            val info = ActivityManager.MemoryInfo()
            context.getSystemService(ActivityManager::class.java).getMemoryInfo(info)
            return if (info.lowMemory) 0 else info.availMem
        }
    }
}

/** `SpeechStream` 생성·`sink.ready()`·`start()` 중 예외가 나면 `engine`을 안전히 닫고 예외를 재전파한다. */
internal fun startSpeechStream(
    engine: SpeechEngine,
    sink: SttSinkHandleInterface,
    maxUtteranceSamples: Int = SpeechStream.MAX_UTTERANCE,
    onOutOfMemory: (() -> Unit)? = null,
    start: (SpeechStream) -> Unit = SpeechStream::start,
): SpeechStream = try {
    SpeechStream(
        engine = engine,
        sink = sink,
        maxUtteranceSamples = maxUtteranceSamples,
        onOutOfMemory = onOutOfMemory,
    ).also {
        sink.ready()
        start(it)
    }
} catch (e: Throwable) {
    try {
        engine.close()
    } catch (closeError: Throwable) {
        e.addSuppressed(closeError)
    }
    throw e
}
