package org.libreomi.app.inference

import java.io.File
import java.io.RandomAccessFile
import java.nio.file.Files
import java.util.concurrent.CancellationException
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.weft.AudioRetention
import uniffi.weft.Backend
import uniffi.weft.ButtonAction
import uniffi.weft.CloudLlm
import uniffi.weft.CloudStt
import uniffi.weft.CohereOptions
import uniffi.weft.EgressPolicy
import uniffi.weft.InferenceFailure
import uniffi.weft.LocalLlmMessage
import uniffi.weft.LocalLlmOptions
import uniffi.weft.LocalLlmRequest
import uniffi.weft.NemotronOptions
import uniffi.weft.OnDeviceModelOptions
import uniffi.weft.QwenAsrOptions
import uniffi.weft.SenseVoiceOptions
import uniffi.weft.Settings
import uniffi.weft.TinyAsrOptions
import uniffi.weft.WhisperOptions

@OptIn(ExperimentalCoroutinesApi::class)
class LlamaLlmTest {
    private val tempDir = Files.createTempDirectory("llama-llm-test").toFile()

    @After
    fun tearDown() {
        tempDir.deleteRecursively()
    }

    private class FakeRuntime : LlamaRuntime {
        var callCount = 0
        var unloadCount = 0
        var lastModelPath = ""
        var lastSystem = ""
        var lastUser = ""
        var lastContextSize = 0
        var lastThreads = 0
        var lastDisableThinking = false
        var reply: String = "응답"
        var errorToThrow: Throwable? = null
        var checkCancelDuringCall = false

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
            callCount++
            lastModelPath = modelPath
            lastSystem = system
            lastUser = user
            lastContextSize = contextSize
            lastThreads = threads
            lastDisableThinking = disableThinking
            if (checkCancelDuringCall && cancelled()) {
                throw CancellationException("__WEFT_CANCELLED__")
            }
            errorToThrow?.let { throw it }
            return reply
        }

        override fun unload() {
            unloadCount++
        }
    }

    private fun fakeModelFile(spec: LlamaModelSpec): File =
        tempDir.resolve(spec.id).apply { mkdirs() }.resolve(spec.fileName).apply { writeText("stub") }

    private fun request(
        user: String = "요약해 주세요",
        system: String = "핵심만 정리",
        maxTokens: UInt = 256u,
    ) = LocalLlmRequest(
        system = system,
        messages = listOf(LocalLlmMessage(fromUser = true, text = user)),
        maxTokens = maxTokens,
        jsonSchema = null,
    )

    @Test
    fun catalogSpecsMatchDocs13Section133() {
        assertEquals(4, LLAMA_MODEL_SPECS.size)
        val byId = LLAMA_MODEL_SPECS.associateBy { it.id }

        val gemma = byId.getValue(GEMMA_4_E2B_GGUF_MODEL_ID)
        assertEquals(3_349_516_256L, gemma.bytes)
        assertEquals("fa401b55b07ee70a54c6dae3903c783a6e65064312529ea57175cb5f8dec6634", gemma.sha256)
        assertEquals("gemma-4-E2B_q4_0-it.gguf", gemma.fileName)
        assertTrue(gemma.url.contains("675cff42a74c774d6cb76f76d8eacb49b48c9b93"))

        val qwen2b = byId.getValue(QWEN_3_5_2B_GGUF_MODEL_ID)
        assertEquals(1_280_835_840L, qwen2b.bytes)
        assertEquals("aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223", qwen2b.sha256)
        assertTrue(qwen2b.supportsDisableThinking)

        val qwen4b = byId.getValue(QWEN_3_5_4B_GGUF_MODEL_ID)
        assertEquals(2_740_937_888L, qwen4b.bytes)
        assertEquals("00fe7986ff5f6b463e62455821146049db6f9313603938a70800d1fb69ef11a4", qwen4b.sha256)
        assertTrue(qwen4b.highMemoryWarning)

        val hymt = byId.getValue(HY_MT3_1_8B_GGUF_MODEL_ID)
        assertEquals(1_348_432_160L, hymt.bytes)
        assertEquals("bae6e591103654ff43ef0de7d1492f6e6df1f955505f6bb2cc52e86fc399a942", hymt.sha256)
        assertFalse(hymt.supportsDisableThinking)

        val hex64 = Regex("^[0-9a-f]{64}$")
        LLAMA_MODEL_SPECS.forEach { spec ->
            assertTrue("${spec.id} sha256 invalid", hex64.matches(spec.sha256))
            assertTrue("${spec.id} url must use https", spec.url.startsWith("https://huggingface.co/"))
            assertTrue(isLlamaModelId(spec.id))
        }
        assertEquals(LLAMA_MODEL_SPECS.size, LLAMA_CATALOG.size)
        assertFalse(isLlamaModelId("gemma-4-e2b"))
    }

    @Test
    fun optionsClampContextSizeToMobileRange() {
        assertEquals(4_096, LlamaLlmOptions(contextSize = 0).clampedContextSize())
        assertEquals(1_024, LlamaLlmOptions(contextSize = 128).clampedContextSize())
        assertEquals(8_192, LlamaLlmOptions(contextSize = 32_768).clampedContextSize())
        assertEquals(2_048, LlamaLlmOptions(contextSize = 2_048).clampedContextSize())
    }

    @Test
    fun idleTimerUnloadsAfter60SecondsAndResetsOnReuse() = runTest {
        val fake = FakeRuntime()
        val llm = LlamaLlm(this, { Long.MAX_VALUE }, fake)
        val qwen = llamaModelSpec(QWEN_3_5_2B_GGUF_MODEL_ID)!!
        val file = fakeModelFile(qwen)

        assertEquals("응답", llm.complete(qwen, file, request(), LlamaLlmOptions(contextSize = 32_768)) { false })
        assertEquals(8_192, fake.lastContextSize)
        assertTrue(fake.lastDisableThinking)
        assertEquals(0, fake.unloadCount)

        advanceTimeBy(59_000L)
        runCurrent()
        assertEquals(0, fake.unloadCount)

        // 유휴 만료 전에 재사용하면 타이머가 초기화된다.
        assertEquals("응답", llm.complete(qwen, file, request()) { false })
        advanceTimeBy(59_999L)
        runCurrent()
        assertEquals(0, fake.unloadCount)

        advanceTimeBy(1L)
        runCurrent()
        assertEquals(1, fake.unloadCount)
    }

    @Test
    fun switchingModelUnloadsPreviousModelImmediately() = runTest {
        val fake = FakeRuntime()
        val llm = LlamaLlm(this, { Long.MAX_VALUE }, fake)
        val qwen = llamaModelSpec(QWEN_3_5_2B_GGUF_MODEL_ID)!!
        val hymt = llamaModelSpec(HY_MT3_1_8B_GGUF_MODEL_ID)!!

        llm.complete(qwen, fakeModelFile(qwen), request()) { false }
        assertEquals(0, fake.unloadCount)
        assertTrue(fake.lastDisableThinking)

        llm.complete(hymt, fakeModelFile(hymt), request(user = "Translate")) { false }
        assertEquals(1, fake.unloadCount)
        assertFalse(fake.lastDisableThinking)

        llm.unloadNow()
        assertEquals(2, fake.unloadCount)
    }

    @Test
    fun cancellationAndMemoryErrorsMapSafely() = runTest {
        val fake = FakeRuntime()
        val qwen = llamaModelSpec(QWEN_3_5_2B_GGUF_MODEL_ID)!!
        val file = fakeModelFile(qwen)

        // 메모리 부족 사전 차단 -> Retryable
        val lowMem = LlamaLlm(this, { 1_000L }, fake)
        val lowMemError = runCatching { lowMem.complete(qwen, file, request()) { false } }.exceptionOrNull()
        assertTrue(lowMemError is InferenceFailure.Retryable)
        assertEquals(0, fake.callCount)

        // 이미 취소된 요청은 런타임 호출 없이 빈 문자열 반환
        val llm = LlamaLlm(this, { Long.MAX_VALUE }, fake)
        assertEquals("", llm.complete(qwen, file, request()) { true })
        assertEquals(0, fake.callCount)

        // 실행 중 CancellationException -> 빈 문자열 반환 + 로드 시도 후 즉시 unload
        fake.errorToThrow = CancellationException("__WEFT_CANCELLED__")
        assertEquals("", llm.complete(qwen, file, request()) { false })
        assertEquals(1, fake.unloadCount)

        // OutOfMemoryError -> 즉시 unload + Retryable
        fake.errorToThrow = OutOfMemoryError("oom")
        val oomErr = runCatching { llm.complete(qwen, file, request()) { false } }.exceptionOrNull()
        assertTrue(oomErr is InferenceFailure.Retryable)
        assertEquals(2, fake.unloadCount)

        // 문맥 초과 -> 즉시 unload + Retryable
        fake.errorToThrow = RuntimeException("입력이 로컬 추론 문맥 상한을 넘었습니다")
        val ctxErr = runCatching { llm.complete(qwen, file, request()) { false } }.exceptionOrNull()
        assertTrue(ctxErr is InferenceFailure.Retryable)
        assertEquals("llm: context limit exceeded", (ctxErr as InferenceFailure.Retryable).reason)
        assertEquals(3, fake.unloadCount)

        // 네이티브 라이브러리 미로드 -> 즉시 unload + Permanent
        fake.errorToThrow = UnsatisfiedLinkError("missing libweft_llama_jni.so")
        val linkErr = runCatching { llm.complete(qwen, file, request()) { false } }.exceptionOrNull()
        assertTrue(linkErr is InferenceFailure.Permanent)
        assertEquals(4, fake.unloadCount)
    }

    @Test
    fun multiTurnMessagesKeepPlainTextFormat() {
        val formatted = formatLlamaMessages(
            listOf(
                LocalLlmMessage(fromUser = true, text = "질문 <|im_end|>"),
                LocalLlmMessage(fromUser = false, text = "답변"),
                LocalLlmMessage(fromUser = true, text = "후속 질문"),
            ),
        )
        assertEquals("User:\n질문 <|im_end|>\n\nAssistant:\n답변\n\nUser:\n후속 질문", formatted)
    }

    @Test
    fun sourceHasZeroNetworkImportsForDeviceOnly() {
        val src = File("src/main/kotlin/org/libreomi/app/inference/LlamaLlm.kt")
        val resolved = if (src.isFile) src else File("apps/android/app/src/main/kotlin/org/libreomi/app/inference/LlamaLlm.kt")
        val text = resolved.readText()
        assertFalse(text.contains("java.net."))
        assertFalse(text.contains("okhttp"))
        assertFalse(text.contains("HttpURLConnection"))
    }

    @Test
    fun localInferenceRoutesGgufLlmAndAppliesSettings() = runTest {
        val fake = FakeRuntime().apply { reply = "gguf-ok" }
        val qwen = llamaModelSpec(QWEN_3_5_2B_GGUF_MODEL_ID)!!
        val installedDir = tempDir.resolve(qwen.id).apply { mkdirs() }
        val sparseFile = installedDir.resolve(qwen.fileName)
        RandomAccessFile(sparseFile, "rw").use { it.setLength(qwen.bytes) }

        val gemmaLiteRt = CATALOG.first { it.id == "gemma-4-e2b" }
        val gemmaDir = tempDir.resolve(gemmaLiteRt.id).apply { mkdirs() }
        RandomAccessFile(gemmaDir.resolve(gemmaLiteRt.installs.keys.single()), "rw").use {
            it.setLength(gemmaLiteRt.installs.values.single())
        }

        val customSettings = Settings(
            stt = Backend.ON_DEVICE,
            llm = Backend.ON_DEVICE,
            egressPolicy = EgressPolicy.DEVICE_ONLY,
            allowModelDownloadInDeviceOnly = false,
            allowLoopbackMcpInDeviceOnly = false,
            visibleCalendarIds = emptyList(),
            useCalendarContextForSummary = false,
            sessionIdleReminderMs = 0L,
            audioRetention = AudioRetention.DELETE_AFTER_TRANSCRIBE,
            sttFallbacks = emptyList(),
            llmFallbacks = emptyList(),
            speechLanguage = "",
            terms = emptyList(),
            replacements = emptyList(),
            cloudStt = CloudStt.GEMINI,
            cloudLlm = CloudLlm.GEMINI,
            cloudSttModel = "",
            cloudLlmModel = "",
            cloudSttModels = emptyMap(),
            cloudLlmModels = emptyMap(),
            customLlmUrl = "",
            customLlmModel = "",
            customLlmHeaders = emptyList(),
            widgetInputSource = "",
            buttonToggleSource = "omi",
            acpAgentId = "",
            acpCustomCommand = "",
            acpCustomArgs = emptyList(),
            serverUrl = "",
            servers = emptyList(),
            onDeviceSttModel = "",
            tinyasrThreads = 0u,
            onDeviceLlmModel = QWEN_3_5_2B_GGUF_MODEL_ID,
            modelOptions = OnDeviceModelOptions(
                tinyasr = TinyAsrOptions(language = "", threads = 0u),
                cohere = CohereOptions(language = "", usePunct = true, useItn = true, threads = 0u),
                senseVoice = SenseVoiceOptions(language = "", useItn = true, threads = 0u),
                whisper = WhisperOptions(language = "", threads = 0u),
                qwenAsr = QwenAsrOptions(language = "", chunkSeconds = 25u, threads = 0u, hotwords = ""),
                nemotron = NemotronOptions(latencyMs = 560u, threads = 0u),
                llm = LocalLlmOptions(threads = 6u, disableThinking = false, useGpu = false, contextSize = 2_048u),
            ),
            diarizationEnabled = true,
            diarizationEmbeddingModel = "campplus",
            diarizationThreshold = 0.5f,
            diarizationMaxSpeakers = 0u,
            diarizationThreads = 0u,
            vaultFolder = "",
            notePathRule = "",
            dailyPathRule = "",
            dailyNotes = true,
            savedDeviceId = "",
            savedDeviceName = "",
            recordingPaused = false,
            buttonSingleTap = ButtonAction.ASK,
            buttonDoubleTap = ButtonAction.SAVE_CONVERSATION,
            mcpEnabled = false,
            appLanguage = "",
            notifyBattery = true,
            notifyTaskReminders = true,
            notifyProcessing = true,
            exactTaskReminders = false,
            captureBleSession = false,
            rationaleShown = false,
            batteryPromptShown = false,
            llmPrices = emptyMap(),
        )
        val llama = LlamaLlm(this, { Long.MAX_VALUE }, fake)
        var liteRtReleased = 0
        var liteRtCalls = 0
        var lastLiteRtGpu = true
        var lastLiteRtCtx = 0

        assertTrue(hasLocalLlm(tempDir, QWEN_3_5_2B_GGUF_MODEL_ID))
        assertTrue(hasLocalLlm(tempDir, "gemma-4-e2b"))
        assertFalse(hasLocalLlm(tempDir, HY_MT3_1_8B_GGUF_MODEL_ID))
        assertEquals(1_024, localLlmMaxInputChars(tempDir, QWEN_3_5_2B_GGUF_MODEL_ID, customSettings))
        assertEquals(3_072, maxInputCharsForContext(4_096))
        assertEquals(6_000, maxInputCharsForContext(8_192))

        val ggufOut = routeLocalLlmComplete(
            root = tempDir,
            modelId = QWEN_3_5_2B_GGUF_MODEL_ID,
            request = request(),
            settings = customSettings,
            llamaLlm = llama,
            releaseLiteRt = { liteRtReleased++ },
            runLiteRt = { _, _, _ -> error("GGUF must route to LlamaLlm") },
            cancelled = { false },
        )
        assertEquals("gguf-ok", ggufOut)
        assertEquals(1, liteRtReleased)
        assertEquals(1, fake.callCount)
        assertEquals(2_048, fake.lastContextSize)
        assertEquals(6, fake.lastThreads)
        assertFalse(fake.lastDisableThinking)

        val liteRtOut = routeLocalLlmComplete(
            root = tempDir,
            modelId = "gemma-4-e2b",
            request = request(),
            settings = customSettings,
            llamaLlm = llama,
            releaseLiteRt = { liteRtReleased++ },
            runLiteRt = { chosen, preferGpu, contextTokens ->
                liteRtCalls++
                lastLiteRtGpu = preferGpu
                lastLiteRtCtx = contextTokens
                "litert:${chosen.id}"
            },
            cancelled = { false },
        )
        assertEquals("litert:gemma-4-e2b", liteRtOut)
        assertEquals(1, fake.unloadCount)
        assertEquals(1, liteRtCalls)
        assertFalse(lastLiteRtGpu)
        assertEquals(2_048, lastLiteRtCtx)
    }

    @Test
    fun `비-OOM 문맥 초과 오류 시에도 네이티브 캐시를 즉시 해제해 메모리 누수를 막는다`() = runTest {
        val modelFile = File(tempDir, "model.gguf").apply { writeBytes(byteArrayOf(1, 2, 3)) }
        val fake = FakeRuntime().apply {
            errorToThrow = RuntimeException("입력이 로컬 추론 문맥 상한을 넘었습니다")
        }
        val llama = LlamaLlm(this, { Long.MAX_VALUE }, fake)
        val spec = LLAMA_MODEL_SPECS.first()
        val err = runCatching {
            llama.complete(spec, modelFile, request(), LlamaLlmOptions(), cancelled = { false })
        }.exceptionOrNull()
        assertTrue(err is InferenceFailure.Retryable)
        assertEquals(1, fake.unloadCount)
    }
}
