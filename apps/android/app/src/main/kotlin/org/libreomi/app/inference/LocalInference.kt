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

/** 전사는 sherpa-onnx(온라인·오프라인), LLM은 LiteRT-LM. 모델은 처음 쓸 때 올리고 쉬면 내린다. */
class LocalInference internal constructor(
    private val root: File,
    private val freeMemory: () -> Long,
    scope: CoroutineScope,
) : OnDevice {
    constructor(context: Context, scope: CoroutineScope) : this(
        modelRoot(context),
        { freeMemory(context) },
        scope,
    )

    private val recognizers = KeyedIdlePool<SttPoolKey, PooledRecognizer>(scope, IDLE_MS, PooledRecognizer::close)
    private val engines = IdlePool(scope, IDLE_MS, ::loadLlm, Engine::close)

    /** 엔진 하나는 한 번에 한 대화만 처리한다. */
    private val llmTurn = ReentrantLock()

    override fun openStt(model: String, language: String, sink: SttSinkHandle): SttStream =
        openStt(model, language, sink as SttSinkHandleInterface)

    internal fun openStt(model: String, language: String, sink: SttSinkHandleInterface): SttStream = guarded("stt") {
        val chosen = pick(ModelKind.STT, model)
        val dir = dirOf(chosen)
        val key = sttPoolKey(chosen, language)
        val lease = recognizers.acquire(key) { loadRecognizer(key, chosen) }
        val engine: SpeechEngine = try {
            when (val pooled = lease.value) {
                is PooledRecognizer.Online -> SherpaSpeech(pooled.recognizer, dir, language, lease::close)
                is PooledRecognizer.Offline -> OfflineSherpaSpeech(pooled.recognizer, dir, lease::close)
            }
        } catch (e: Throwable) {
            lease.close()
            throw e
        }
        startSpeechStream(engine, sink)
    }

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
            SpeechBackendKind.ONLINE_STREAMING -> PooledRecognizer.Online(openRecognizer(dir))
            SpeechBackendKind.OFFLINE_UTTERANCE ->
                PooledRecognizer.Offline(openOfflineRecognizer(model, dir, key.language))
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
        throw InferenceFailure.Retryable("$what: out of memory")
    } catch (e: LiteRtLmJniException) {
        val code = Regex("Status Code: \\d+").find(e.message.orEmpty())?.value
        // 상태 코드가 없는 것은 모델을 열지 못한 것이다. 다시 해도 같다.
        if (code == null) throw InferenceFailure.Permanent("$what: cannot open the model")
        throw InferenceFailure.Retryable("$what: $code")
    } catch (e: Exception) {
        // C++의 `bad_alloc`도 평범한 예외로 온다.
        if ("alloc" in e.message.orEmpty()) throw InferenceFailure.Retryable("$what: out of memory")
        throw InferenceFailure.Permanent("$what: cannot open the model (${e.javaClass.simpleName})")
    } catch (e: LinkageError) {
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
    start: (SpeechStream) -> Unit = SpeechStream::start,
): SpeechStream = try {
    SpeechStream(engine, sink).also {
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
