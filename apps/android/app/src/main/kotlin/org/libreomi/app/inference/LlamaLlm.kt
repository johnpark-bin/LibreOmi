package org.libreomi.app.inference

import java.io.File
import java.util.concurrent.CancellationException
import java.util.concurrent.TimeUnit
import java.util.concurrent.locks.ReentrantLock
import java.util.function.BooleanSupplier
import kotlin.concurrent.withLock
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import uniffi.weft.InferenceFailure
import uniffi.weft.LocalLlmMessage
import uniffi.weft.LocalLlmRequest
import uniffi.weft.Settings

/** Android `libweft_llama` GGUF 모델 ID. */
const val GEMMA_4_E2B_GGUF_MODEL_ID = "gemma-4-e2b-qat-q4-gguf"
const val QWEN_3_5_2B_GGUF_MODEL_ID = "qwen3.5-2b-q4-k-m"
const val QWEN_3_5_4B_GGUF_MODEL_ID = "qwen3.5-4b-q4-k-m"
const val HY_MT3_1_8B_GGUF_MODEL_ID = "hy-mt3-1.8b-q4-k-m"

const val MIN_LLAMA_CONTEXT_SIZE = 1_024
const val DEFAULT_LLAMA_CONTEXT_SIZE = 4_096
const val MAX_LLAMA_CONTEXT_SIZE = 8_192
const val DEFAULT_LLAMA_IDLE_MS = 60_000L

private const val LLAMA_CANCELLED_MARKER = "__WEFT_CANCELLED__"

/**
 * Android 심볼 격리 `libweft_llama` GGUF 모델 정본 메타데이터.
 * URL·크기·SHA-256의 원본은 `docs/13-model-selection.md` §13.3이다.
 */
data class LlamaModelSpec(
    val id: String,
    val family: String,
    val displayName: String,
    val fileName: String,
    val url: String,
    val bytes: Long,
    val sha256: String,
    val memoryBytes: Long,
    val license: String,
    val supportsDisableThinking: Boolean,
    val highMemoryWarning: Boolean,
) {
    fun toCatalogModel(): CatalogModel = CatalogModel(
        id = id,
        kind = ModelKind.LLM,
        name = displayName,
        recommended = false,
        files = listOf(RemoteFile(url = url, bytes = bytes, sha256 = sha256)),
        memoryBytes = memoryBytes,
        cpuMemoryBytes = memoryBytes,
        highMemoryWarning = highMemoryWarning,
    )
}

val LLAMA_MODEL_SPECS: List<LlamaModelSpec> = listOf(
    LlamaModelSpec(
        id = GEMMA_4_E2B_GGUF_MODEL_ID,
        family = "gemma",
        displayName = "Gemma 4 E2B QAT Q4 (GGUF)",
        fileName = "gemma-4-E2B_q4_0-it.gguf",
        url = "https://huggingface.co/google/gemma-4-E2B-it-qat-q4_0-gguf/resolve/675cff42a74c774d6cb76f76d8eacb49b48c9b93/gemma-4-E2B_q4_0-it.gguf",
        bytes = 3_349_516_256L,
        sha256 = "fa401b55b07ee70a54c6dae3903c783a6e65064312529ea57175cb5f8dec6634",
        memoryBytes = 4_200_000_000L,
        license = "Apache-2.0",
        supportsDisableThinking = false,
        highMemoryWarning = true,
    ),
    LlamaModelSpec(
        id = QWEN_3_5_2B_GGUF_MODEL_ID,
        family = "qwen",
        displayName = "Qwen3.5 2B Q4_K_M (GGUF)",
        fileName = "Qwen3.5-2B-Q4_K_M.gguf",
        url = "https://huggingface.co/unsloth/Qwen3.5-2B-GGUF/resolve/f6d5376be1edb4d416d56da11e5397a961aca8ae/Qwen3.5-2B-Q4_K_M.gguf",
        bytes = 1_280_835_840L,
        sha256 = "aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223",
        memoryBytes = 2_000_000_000L,
        license = "Apache-2.0",
        supportsDisableThinking = true,
        highMemoryWarning = false,
    ),
    LlamaModelSpec(
        id = QWEN_3_5_4B_GGUF_MODEL_ID,
        family = "qwen",
        displayName = "Qwen3.5 4B Q4_K_M (GGUF)",
        fileName = "Qwen3.5-4B-Q4_K_M.gguf",
        url = "https://huggingface.co/unsloth/Qwen3.5-4B-GGUF/resolve/e87f176479d0855a907a41277aca2f8ee7a09523/Qwen3.5-4B-Q4_K_M.gguf",
        bytes = 2_740_937_888L,
        sha256 = "00fe7986ff5f6b463e62455821146049db6f9313603938a70800d1fb69ef11a4",
        memoryBytes = 3_600_000_000L,
        license = "Apache-2.0",
        supportsDisableThinking = true,
        highMemoryWarning = true,
    ),
    LlamaModelSpec(
        id = HY_MT3_1_8B_GGUF_MODEL_ID,
        family = "hy-mt",
        displayName = "Hy-MT3 1.8B Q4_K_M (GGUF)",
        fileName = "Hy-MT3-1.8B-Q4_K_M.gguf",
        url = "https://huggingface.co/tencent/Hy-MT3-1.8B-GGUF/resolve/02969629feae5b30a9c084179517a5de188f8862/Hy-MT3-1.8B-Q4_K_M.gguf",
        bytes = 1_348_432_160L,
        sha256 = "bae6e591103654ff43ef0de7d1492f6e6df1f955505f6bb2cc52e86fc399a942",
        memoryBytes = 1_900_000_000L,
        license = "Apache-2.0",
        supportsDisableThinking = false,
        highMemoryWarning = false,
    ),
)

/** `UM-05`에서 `ModelCatalog.kt`와 합쳐 쓸 수 있는 카탈로그 뷰. */
val LLAMA_CATALOG: List<CatalogModel> = LLAMA_MODEL_SPECS.map(LlamaModelSpec::toCatalogModel)

fun isLlamaModelId(id: String): Boolean = LLAMA_MODEL_SPECS.any { it.id == id }

fun llamaModelSpec(id: String): LlamaModelSpec? = LLAMA_MODEL_SPECS.find { it.id == id }

/** 설치된 `libweft_llama` GGUF 모델 폴더와 스펙을 찾는다. */
fun resolveInstalledLlamaModel(root: File, id: String): Pair<LlamaModelSpec, File>? {
    val spec = llamaModelSpec(id) ?: return null
    val dir = spec.toCatalogModel().installedIn(root) ?: return null
    val file = dir.resolve(spec.fileName)
    return if (file.isFile && file.length() == spec.bytes) spec to file else null
}

/** `libweft_llama` 실행 옵션. `contextSize`는 모바일 보호 범위(`1024..=8192`)로 클램핑된다. */
data class LlamaLlmOptions(
    val contextSize: Int = DEFAULT_LLAMA_CONTEXT_SIZE,
    val threads: Int = 0,
    val disableThinking: Boolean = true,
) {
    fun clampedContextSize(): Int =
        if (contextSize <= 0) {
            DEFAULT_LLAMA_CONTEXT_SIZE
        } else {
            contextSize.coerceIn(MIN_LLAMA_CONTEXT_SIZE, MAX_LLAMA_CONTEXT_SIZE)
        }

    fun clampedThreads(): Int = threads.coerceIn(0, 16)
}

/** `Settings.modelOptions.llm`을 `LlamaLlmOptions`로 변환한다. */
internal fun llamaOptionsFromSettings(settings: Settings?): LlamaLlmOptions {
    val opt = settings?.modelOptions?.llm ?: return LlamaLlmOptions()
    return LlamaLlmOptions(
        contextSize = opt.contextSize.toInt(),
        threads = opt.threads.toInt(),
        disableThinking = opt.disableThinking,
    )
}

/** 컨텍스트 크기(`1024..=8192`)에 맞춰 한국어 기준 안전 입력 글자 수 상한을 계산한다. */
internal fun maxInputCharsForContext(contextSize: Int, maxChars: Int = 6_000): Int {
    val clamped = if (contextSize <= 0) {
        DEFAULT_LLAMA_CONTEXT_SIZE
    } else {
        contextSize.coerceIn(MIN_LLAMA_CONTEXT_SIZE, MAX_LLAMA_CONTEXT_SIZE)
    }
    return if (clamped >= MAX_LLAMA_CONTEXT_SIZE) {
        maxChars
    } else {
        (clamped - 1_024).coerceIn(512, maxChars)
    }
}

/** LiteRT-LM(Java 25 바이트코드) 로드 없이 JVM 17에서 검증할 수 있는 LLM 공존 라우터. */
internal fun findInstalledCatalogModel(root: File, kind: ModelKind, id: String): CatalogModel? {
    val known = CATALOG.filter { it.kind == kind }
    val chosen = known.find { it.id == id }
    val candidates = if (chosen != null) listOf(chosen) else known.sortedByDescending { it.recommended }
    return candidates.find { it.installedIn(root) != null }
}

internal fun hasLocalLlm(root: File, modelId: String): Boolean {
    val chosen = findInstalledCatalogModel(root, ModelKind.LLM, modelId) ?: return false
    return if (isLlamaModelId(chosen.id)) {
        resolveInstalledLlamaModel(root, chosen.id) != null
    } else {
        true
    }
}

internal fun localLlmMaxInputChars(root: File, modelId: String, settings: Settings?): Int {
    val chosenId = findInstalledCatalogModel(root, ModelKind.LLM, modelId)?.id ?: modelId
    val ctx = settings?.modelOptions?.llm?.contextSize?.toInt()
        ?: if (isLlamaModelId(chosenId)) DEFAULT_LLAMA_CONTEXT_SIZE else MAX_LLAMA_CONTEXT_SIZE
    return maxInputCharsForContext(ctx)
}

internal fun routeLocalLlmComplete(
    root: File,
    modelId: String,
    request: LocalLlmRequest,
    settings: Settings?,
    llamaLlm: LlamaLlm,
    releaseLiteRt: () -> Unit,
    runLiteRt: (chosen: CatalogModel, preferGpu: Boolean, contextTokens: Int) -> String,
    cancelled: () -> Boolean,
): String {
    val chosen = findInstalledCatalogModel(root, ModelKind.LLM, modelId) ?: throw InferenceFailure.ModelMissing()
    return if (isLlamaModelId(chosen.id)) {
        releaseLiteRt()
        llamaLlm.complete(
            modelId = chosen.id,
            root = root,
            request = request,
            options = llamaOptionsFromSettings(settings),
            cancelled = cancelled,
        )
    } else {
        llamaLlm.unloadNow()
        val llmOpt = settings?.modelOptions?.llm
        val preferGpu = llmOpt?.useGpu ?: true
        val contextTokens = llmOpt?.contextSize?.toInt()
            ?.let { if (it <= 0) MAX_LLAMA_CONTEXT_SIZE else it.coerceIn(MIN_LLAMA_CONTEXT_SIZE, MAX_LLAMA_CONTEXT_SIZE) }
            ?: MAX_LLAMA_CONTEXT_SIZE
        runLiteRt(chosen, preferGpu, contextTokens)
    }
}

/** JVM 단위 테스트에서 네이티브 JNI를 대역으로 교체할 수 있게 분리한 런타임 경계. */
internal interface LlamaRuntime {
    fun complete(
        modelPath: String,
        system: String,
        user: String,
        maxTokens: Int,
        contextSize: Int,
        threads: Int,
        disableThinking: Boolean,
        cancelled: () -> Boolean,
    ): String

    fun unload()
}

/**
 * 초소형 C JNI 브리지(`libweft_llama_jni.so`)를 지연 로드하고, 내부에서 `libweft_llama.so`를
 * `RTLD_NOW | RTLD_LOCAL`로 열어 `sherpa-onnx`·`LiteRT-LM`과 심볼 충돌 없이 실행한다.
 */
object LlamaLlmBridge : LlamaRuntime {
    private val loadLock = Any()

    @Volatile
    private var loaded = false

    private fun ensureLoaded() {
        if (loaded) return
        synchronized(loadLock) {
            if (!loaded) {
                System.loadLibrary("weft_llama_jni")
                loaded = true
            }
        }
    }

    override fun complete(
        modelPath: String,
        system: String,
        user: String,
        maxTokens: Int,
        contextSize: Int,
        threads: Int,
        disableThinking: Boolean,
        cancelled: () -> Boolean,
    ): String {
        ensureLoaded()
        val supplier = BooleanSupplier {
            try {
                cancelled()
            } catch (_: Throwable) {
                true
            }
        }
        val bytes = nativeComplete(
            modelPathUtf8 = modelPath.toByteArray(Charsets.UTF_8),
            systemUtf8 = system.toByteArray(Charsets.UTF_8),
            userUtf8 = user.toByteArray(Charsets.UTF_8),
            maxTokens = maxTokens,
            contextSize = contextSize,
            threads = threads,
            disableThinking = disableThinking,
            cancelSupplier = supplier,
        ) ?: throw IllegalStateException("weft_llama_complete returned null")
        return bytes.toString(Charsets.UTF_8)
    }

    override fun unload() {
        if (!loaded) return
        nativeUnload()
    }

    private external fun nativeComplete(
        modelPathUtf8: ByteArray,
        systemUtf8: ByteArray,
        userUtf8: ByteArray,
        maxTokens: Int,
        contextSize: Int,
        threads: Int,
        disableThinking: Boolean,
        cancelSupplier: BooleanSupplier?,
    ): ByteArray?

    private external fun nativeUnload()
}

/**
 * 다중 턴 메시지를 일반 텍스트로 평탄화해 모두 Rust 측 `parse_special = false` 구간에 가둔다.
 * 사용자 발화 속 ChatML·제어 토큰이 특수 토큰으로 해석되지 않도록 한다.
 */
internal fun formatLlamaMessages(messages: List<LocalLlmMessage>): String {
    if (messages.isEmpty()) throw InferenceFailure.Permanent("llm: empty prompt")
    if (messages.size == 1) return messages.single().text
    return buildString {
        messages.forEachIndexed { index, msg ->
            if (index > 0) append("\n\n")
            append(if (msg.fromUser) "User:\n" else "Assistant:\n")
            append(msg.text)
        }
    }
}

/**
 * `DeviceOnly` 모드에서 외부 네트워크 요청 0회로 로컬 GGUF 추론을 수행한다.
 * 단일 모델만 메모리에 유지하며, 마지막 추론 후 60초 동안 유휴 상태이면 `unload()`로 해제한다.
 */
class LlamaLlm internal constructor(
    private val scope: CoroutineScope,
    private val freeMemory: () -> Long,
    private val runtime: LlamaRuntime = LlamaLlmBridge,
    private val idleMs: Long = DEFAULT_LLAMA_IDLE_MS,
) {
    private val llmTurn = ReentrantLock()
    private val stateLock = Any()
    private var activeUsers = 0
    private var loadedModelId: String? = null
    private var idleJob: Job? = null

    fun complete(
        modelId: String,
        root: File,
        request: LocalLlmRequest,
        options: LlamaLlmOptions = LlamaLlmOptions(),
        cancelled: () -> Boolean,
    ): String {
        val (spec, modelFile) = resolveInstalledLlamaModel(root, modelId)
            ?: throw InferenceFailure.ModelMissing()
        return complete(spec, modelFile, request, options, cancelled)
    }

    fun complete(
        spec: LlamaModelSpec,
        modelFile: File,
        request: LocalLlmRequest,
        options: LlamaLlmOptions = LlamaLlmOptions(),
        cancelled: () -> Boolean,
    ): String {
        if (!modelFile.isFile) throw InferenceFailure.ModelMissing()
        if (cancelled()) return ""

        while (!llmTurn.tryLock(50, TimeUnit.MILLISECONDS)) {
            if (cancelled()) return ""
        }

        var evictImmediately = false
        var attemptedLoad = false
        try {
            if (cancelled()) return ""
            val needSwitchUnload = synchronized(stateLock) {
                idleJob?.cancel()
                idleJob = null
                activeUsers++
                loadedModelId != null && loadedModelId != spec.id
            }
            if (needSwitchUnload) {
                runtime.unload()
                synchronized(stateLock) { loadedModelId = null }
            }
            if (freeMemory() < spec.memoryBytes) {
                throw InferenceFailure.Retryable("not enough memory")
            }

            val userPrompt = formatLlamaMessages(request.messages)
            val effectiveDisableThinking = options.disableThinking && spec.supportsDisableThinking
            attemptedLoad = true
            val raw = runtime.complete(
                modelPath = modelFile.path,
                system = request.system,
                user = userPrompt,
                maxTokens = request.maxTokens.toInt().coerceAtLeast(0),
                contextSize = options.clampedContextSize(),
                threads = options.clampedThreads(),
                disableThinking = effectiveDisableThinking,
                cancelled = cancelled,
            )
            synchronized(stateLock) { loadedModelId = spec.id }
            return if (cancelled()) "" else raw
        } catch (e: InferenceFailure) {
            throw e
        } catch (_: CancellationException) {
            if (attemptedLoad) evictImmediately = true
            return ""
        } catch (_: OutOfMemoryError) {
            evictImmediately = true
            throw InferenceFailure.Retryable("llm: out of memory")
        } catch (e: LinkageError) {
            if (attemptedLoad) evictImmediately = true
            throw InferenceFailure.Permanent("llm: ${e.javaClass.simpleName}")
        } catch (e: Exception) {
            val msg = e.message.orEmpty()
            if (attemptedLoad) evictImmediately = true
            if (LLAMA_CANCELLED_MARKER in msg || cancelled()) return ""
            val lower = msg.lowercase()
            when {
                "alloc" in lower || "out of memory" in lower || "oom" in lower ||
                    "memory" in lower || "메모리" in msg || "부족" in msg -> {
                    throw InferenceFailure.Retryable("llm: out of memory")
                }
                "문맥 상한" in msg || "context" in lower || "최대 길이" in msg || "허용 범위" in msg -> {
                    throw InferenceFailure.Retryable("llm: context limit exceeded")
                }
                else -> {
                    throw InferenceFailure.Permanent("llm: cannot open the model (${e.javaClass.simpleName})")
                }
            }
        } finally {
            var shouldUnloadNow = false
            var targetToSchedule: String? = null
            synchronized(stateLock) {
                activeUsers = (activeUsers - 1).coerceAtLeast(0)
                if (evictImmediately && activeUsers == 0) {
                    idleJob?.cancel()
                    idleJob = null
                    loadedModelId = null
                    shouldUnloadNow = true
                } else if (activeUsers == 0 && loadedModelId != null) {
                    targetToSchedule = loadedModelId
                }
            }
            if (shouldUnloadNow) {
                runtime.unload()
            } else if (targetToSchedule != null) {
                scheduleIdleUnload(targetToSchedule)
            }
            llmTurn.unlock()
        }
    }

    /** 메모리 압박이나 명시적 종료 시 캐시된 GGUF 모델을 즉시 해제한다. */
    fun unloadNow() {
        llmTurn.withLock {
            val shouldUnload = synchronized(stateLock) {
                idleJob?.cancel()
                idleJob = null
                val hadModel = loadedModelId != null
                loadedModelId = null
                hadModel
            }
            if (shouldUnload) runtime.unload()
        }
    }

    private fun scheduleIdleUnload(modelId: String) {
        val job = scope.launch {
            delay(idleMs)
            if (!llmTurn.tryLock()) return@launch
            try {
                val doUnload = synchronized(stateLock) {
                    if (activeUsers == 0 && loadedModelId == modelId) {
                        loadedModelId = null
                        idleJob = null
                        true
                    } else {
                        false
                    }
                }
                if (doUnload) runtime.unload()
            } finally {
                llmTurn.unlock()
            }
        }
        synchronized(stateLock) {
            idleJob?.cancel()
            idleJob = job
        }
    }
}
