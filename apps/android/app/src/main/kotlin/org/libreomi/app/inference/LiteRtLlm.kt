package org.libreomi.app.inference

import com.google.ai.edge.litertlm.Backend
import com.google.ai.edge.litertlm.Contents
import com.google.ai.edge.litertlm.Conversation
import com.google.ai.edge.litertlm.ConversationConfig
import com.google.ai.edge.litertlm.Engine
import com.google.ai.edge.litertlm.EngineConfig
import com.google.ai.edge.litertlm.LiteRtLmJniException
import com.google.ai.edge.litertlm.Message
import com.google.ai.edge.litertlm.MessageCallback
import com.google.ai.edge.litertlm.ResponseFormat
import com.google.ai.edge.litertlm.SamplerConfig
import java.io.File
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlin.random.Random
import uniffi.weft.LocalLlmMessage
import uniffi.weft.LocalLlmRequest

/** 입력과 출력을 합친 토큰 수. 클수록 메모리를 더 쓴다. */
private const val CONTEXT_TOKENS = 8_192

/** 한국어가 글자마다 거의 토큰 하나를 쓴다고 보고, 답이 쓸 자리를 남긴 글자 수. */
internal const val MAX_INPUT_CHARS = 6_000

/**
 * GPU로 열고, 안 되면 CPU로 연다. 드라이버가 앱을 통째로 죽일 수도 있어 시도하기 전에 표시를 남긴다.
 * 표시가 남아 있으면 다음부터 바로 CPU를 쓴다. 모델을 지우고 다시 받으면 다시 시도한다.
 */
internal fun openLlm(
    model: CatalogModel,
    dir: File,
    needMemory: (Long) -> Unit,
    preferGpu: Boolean = true,
    contextTokens: Int = CONTEXT_TOKENS,
): Engine {
    // 가중치를 바꿔 둔 사본이 수백 MB라 모델과 함께 지워지는 곳에 둔다.
    val cacheDir = dir.resolve("cache").apply { mkdirs() }
    val path = dir.resolve(model.installs.keys.single()).path
    val maxTokens = if (contextTokens <= 0) {
        CONTEXT_TOKENS
    } else {
        contextTokens.coerceIn(MIN_LLAMA_CONTEXT_SIZE, MAX_LLAMA_CONTEXT_SIZE)
    }
    fun open(backend: Backend) =
        Engine(EngineConfig(path, backend, maxNumTokens = maxTokens, cacheDir = cacheDir.path))
            .also { it.initialize() }

    val gpuFailed = cacheDir.resolve("gpu-failed")
    if (preferGpu && !gpuFailed.exists()) {
        needMemory(model.memoryBytes)
        gpuFailed.createNewFile()
        try {
            return open(Backend.GPU()).also { gpuFailed.delete() }
        } catch (_: LiteRtLmJniException) {
            // CPU는 캐시를 따로 만든다. 쓰지 않을 GPU의 사본은 지운다.
            cacheDir.listFiles()?.filter { it != gpuFailed }?.forEach { it.delete() }
        }
    }
    needMemory(model.cpuMemoryBytes)
    return open(Backend.CPU())
}

/** 취소되면 `null`. */
internal fun generate(engine: Engine, request: LocalLlmRequest, cancelled: () -> Boolean): String? {
    val schema = request.jsonSchema?.let(ResponseFormat::json)
    return try {
        generate(engine, request, schema, cancelled)
    } catch (e: LiteRtLmJniException) {
        if (schema == null) throw e
        // 형식 강제를 지원하지 않는 백엔드일 수 있다. 코어는 느슨한 JSON도 읽는다.
        generate(engine, request, null, cancelled)
    }
}

private fun generate(
    engine: Engine,
    request: LocalLlmRequest,
    format: ResponseFormat?,
    cancelled: () -> Boolean,
): String? {
    if (cancelled()) return null
    val config = ConversationConfig(
        systemInstruction = Contents.of(request.system),
        initialMessages = request.messages.dropLast(1).map(::message),
        // 씨앗을 바꿔야 읽을 수 없는 답이 나왔을 때 다시 하는 뜻이 있다.
        samplerConfig = SamplerConfig(topK = 40, topP = 0.95, temperature = 0.3, seed = Random.nextInt()),
        maxOutputToken = request.maxTokens.toInt(),
        enableResponseFormat = format != null,
    )
    return engine.createConversation(config).use { conversation ->
        conversation.answer(message(request.messages.last()), format, cancelled)
    }
}

private fun message(m: LocalLlmMessage) = if (m.fromUser) Message.user(m.text) else Message.model(m.text)

private fun Conversation.answer(message: Message, format: ResponseFormat?, cancelled: () -> Boolean): String? {
    val text = StringBuilder()
    val ended = CountDownLatch(1)
    var error: Throwable? = null
    val callback = object : MessageCallback {
        override fun onMessage(message: Message) {
            text.append(message.toString())
        }
        override fun onDone() = ended.countDown()
        override fun onError(throwable: Throwable) {
            error = throwable
            ended.countDown()
        }
    }
    sendMessageStream(message, callback, responseFormat = format)
    // 취소해도 끝났다는 답을 받은 뒤에 돌아간다. 그 전에 대화를 닫으면 쓰는 중인 메모리를 해제한다.
    var stopping = false
    while (!ended.await(50, TimeUnit.MILLISECONDS)) {
        if (!stopping && cancelled()) {
            stopping = true
            cancelProcess()
        }
    }
    if (stopping) return null
    error?.let { throw it }
    return text.toString()
}
