package org.libreomi.app.inference

import java.nio.file.Files
import java.security.MessageDigest
import java.util.concurrent.CountDownLatch
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.delay
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.weft.AudioRetention
import uniffi.weft.Backend
import uniffi.weft.ButtonAction
import uniffi.weft.CloudLlm
import uniffi.weft.CloudStt
import uniffi.weft.CohereOptions
import uniffi.weft.EgressPolicy
import uniffi.weft.LocalLlmOptions
import uniffi.weft.NemotronOptions
import uniffi.weft.OnDeviceModelOptions
import uniffi.weft.QwenAsrOptions
import uniffi.weft.SenseVoiceOptions
import uniffi.weft.Settings
import uniffi.weft.SttSinkHandleInterface
import uniffi.weft.TinyAsrOptions
import uniffi.weft.WhisperOptions

private const val T0 = 1_700_000_000_000L

class SpeechStreamTest {
    private val events = LinkedBlockingQueue<String>()
    private val sink = object : SttSinkHandleInterface {
        override fun ready() = add("ready")
        override fun overloaded() = add("overloaded")
        override fun partial(text: String) = Unit
        override fun finished() = add("finished")
        override fun failed(reason: String) = add("failed $reason")
        override fun segment(text: String, startAt: Long, endAt: Long) = add("$text ${startAt - T0} ${endAt - T0}")
        override fun segmentWithSpeaker(text: String, startAt: Long, endAt: Long, speakerId: Long) =
            segment(text, startAt, endAt)
        private fun add(event: String) {
            events += event
        }
    }

    /** 소리가 있는 창을 말로 본다. 실제 VAD처럼 0.25초 뒤에 알리고 0.5초 조용하면 끝낸다. */
    private inner class FakeEngine : SpeechEngine {
        var loud = 0
        var quiet = 0
        var speaking = false
        var accepted = 0
        val heard = LinkedBlockingQueue<Int>()
        val closed = CountDownLatch(1)

        /** 있으면 풀릴 때까지 막는다. */
        var gate: CountDownLatch? = null
        var error: Throwable? = null

        override fun isSpeech(window: FloatArray): Boolean {
            gate?.await()
            error?.let { throw it }
            if (window[0] != 0f) {
                loud += window.size
                quiet = 0
                if (loud > SpeechStream.MIN_SPEECH) speaking = true
            } else {
                loud = 0
                quiet += window.size
                if (quiet >= SpeechStream.MIN_SILENCE) speaking = false
            }
            return speaking
        }
        override fun accept(samples: FloatArray): String {
            accepted += samples.count { it != 0f }
            return "말"
        }
        override fun endUtterance() = "말".also {
            heard += accepted
            accepted = 0
        }
        override fun resetSpeech() {
            speaking = false
            loud = 0
        }
        override fun close() = closed.countDown()
    }

    private val engine = FakeEngine()
    private val stream = SpeechStream(engine, sink)

    /** `ms`만큼의 소리나 침묵을 0.1초씩 넣고 다음 시각을 돌려준다. */
    private fun feed(at: Long, ms: Int, loud: Boolean): Long {
        val chunk = ByteArray(3_200) { if (loud) 1 else 0 }
        repeat(ms / 100) { stream.feed(chunk, T0 + at + it * 100) }
        return at + ms
    }

    private fun next() = events.poll(5, TimeUnit.SECONDS)

    /** `text 시작 끝`의 시각이 앞 여백(200 ms) 안에서 맞는지 본다. */
    private fun assertSegment(start: Long, end: Long) {
        val event = generateSequence { next() }.first { it != "overloaded" && it != "ready" }
        val (text, from, to) = event.split(' ')
        assertEquals("말", text)
        assertTrue("start $from", from.toLong() in start - 200..start + 50)
        assertTrue("end $to", to.toLong() in end - 50..end + 50)
    }

    @Test
    fun `발화마다 시각이 맞는 조각을 낸다`() {
        stream.start()
        var at = feed(0, 1_000, false)
        at = feed(at, 2_000, true)
        at = feed(at, 1_000, false)
        at = feed(at, 700, true)
        stream.finish()
        assertSegment(1_000, 3_000)
        // 끝나지 않은 발화도 정지할 때 나온다.
        assertSegment(4_000, 4_700)
        assertEquals("finished", next())
        assertTrue(engine.closed.await(5, TimeUnit.SECONDS))
        assertEquals(0u, stream.feed(ByteArray(3_200), T0))
        assertNull(events.poll())
    }

    @Test
    fun `끊어 말한 첫 낱말도 인식기에 넣고 앞 발화는 다시 넣지 않는다`() {
        stream.start()
        var at = feed(0, 1_000, true)
        at = feed(at, 600, false)
        // VAD가 말로 세지 않는 짧은 소리 뒤에 말이 이어진다.
        at = feed(at, 200, true)
        at = feed(at, 200, false)
        feed(at, 1_000, true)
        stream.finish()
        assertTrue(engine.closed.await(5, TimeUnit.SECONDS))
        val (first, second) = engine.heard.map { it / 16 }
        assertTrue("$first", first in 950..1_050)
        assertTrue("$second", second in 1_150..1_250)
    }

    @Test
    fun `빠진 오디오 위로 조각이 걸치지 않는다`() {
        stream.start()
        val at = feed(0, 1_000, true)
        feed(at + 60_000, 1_000, true)
        stream.finish()
        assertSegment(0, 1_000)
        assertSegment(61_000, 62_000)
        assertEquals("finished", next())
    }

    @Test
    fun `쉬지 않는 말은 30초에서 끊는다`() {
        stream.start()
        feed(0, 40_000, true)
        stream.finish()
        assertSegment(0, 30_000)
        assertSegment(30_000, 40_000)
        assertEquals("finished", generateSequence { next() }.first { it != "ready" })
    }

    @Test
    fun `밀린 길이를 돌려주고 밀리면 알린다`() {
        val gate = CountDownLatch(1)
        engine.gate = gate
        stream.start()
        assertEquals(100u, stream.feed(ByteArray(3_200), T0))
        assertEquals(100u, stream.feed(ByteArray(0), T0))
        feed(100, 19_900, false)
        assertNull(events.poll())
        assertEquals(20_100u, stream.feed(ByteArray(3_200), T0 + 20_000))
        assertEquals("overloaded", events.poll())
        gate.countDown()
        assertEquals("ready", next())
        stream.finish()
        assertEquals("finished", next())
        assertEquals(0u, stream.feed(ByteArray(0), T0))
    }

    @Test
    fun `버리면 남은 것을 처리하지 않고 닫는다`() {
        val gate = CountDownLatch(1)
        engine.gate = gate
        stream.start()
        feed(0, 60_000, true)
        stream.abort()
        stream.abort()
        // 쓰는 중에는 닫지 않는다.
        assertEquals(1, engine.closed.count)
        gate.countDown()
        assertTrue(engine.closed.await(1, TimeUnit.SECONDS))
        assertEquals("overloaded", events.poll())
        assertNull(events.poll())
    }

    @Test
    fun `인식기가 실패하면 알리고 닫는다`() {
        engine.error = OutOfMemoryError()
        stream.start()
        feed(0, 1_000, true)
        assertEquals("failed recognizer: OutOfMemoryError", next())
        assertTrue(engine.closed.await(5, TimeUnit.SECONDS))
    }

    @Test
    fun `PCM을 부호 있는 리틀엔디언으로 읽는다`() {
        assertArrayEquals(
            floatArrayOf(0f, -1f, 32_767 / 32_768f, 128 / 32_768f),
            toFloats(byteArrayOf(0, 0, 0, -128, -1, 127, -128, 0, 9)), 0f,
        )
    }

    @Test
    fun `쓰는 중인 모델은 닫지 않고 쉬면 닫는다`() = runBlocking {
        fun model(id: String) = CatalogModel(id, ModelKind.LLM, id, true, emptyList(), 0)
        val log = LinkedBlockingQueue<String>()
        val pool = IdlePool(this, 200, { it.id.also { id -> log += "open $id" } }, { log += "close $it" })
        val a1 = pool.acquire(model("a"))
        val a2 = pool.acquire(model("a"))
        a1.close()
        a1.close()
        val b = pool.acquire(model("b"))
        assertEquals(listOf("open a", "open b"), log.toList())
        a2.close()
        assertEquals("close a", log.last())
        b.close()
        delay(100)
        pool.acquire(model("b")).close()
        delay(150)
        assertEquals("close a", log.last())
        delay(200)
        assertEquals("close b", log.last())
        assertEquals(4, log.size)
    }

    @Test
    fun `Cohere와 SenseVoice 언어 매핑이 명시 언어와 안전 폴백 규칙을 따른다`() {
        assertEquals("ko", resolveCohereLanguage("ko", deviceLang = "en"))
        assertEquals("ko", resolveCohereLanguage("KO-KR", deviceLang = "en"))
        assertEquals("zh", resolveCohereLanguage("zh_TW", deviceLang = "en"))
        assertEquals("ja", resolveCohereLanguage("ja-JP", deviceLang = "ko"))
        // 빈 값·auto·미지원 언어는 기기 지원 언어로 폴백한다.
        assertEquals("ko", resolveCohereLanguage("", deviceLang = "ko"))
        assertEquals("fr", resolveCohereLanguage("auto", deviceLang = "fr-FR"))
        assertEquals("de", resolveCohereLanguage("ru", deviceLang = "de"))
        // 기기 언어도 미지원이면 영어로 폴백한다.
        assertEquals("en", resolveCohereLanguage("", deviceLang = "tr"))
        assertEquals("en", resolveCohereLanguage("auto", deviceLang = "uk"))
        assertEquals(14, COHERE_SUPPORTED_LANGUAGES.size)

        assertEquals("auto", resolveSenseVoiceLanguage(""))
        assertEquals("auto", resolveSenseVoiceLanguage("   "))
        assertEquals("auto", resolveSenseVoiceLanguage("auto"))
        assertEquals("ko", resolveSenseVoiceLanguage("ko-KR"))
        assertEquals("en", resolveSenseVoiceLanguage("EN_US"))
        assertEquals("ja", resolveSenseVoiceLanguage("ja"))
        assertEquals("zh", resolveSenseVoiceLanguage("zh-CN"))
        assertEquals("yue", resolveSenseVoiceLanguage("yue"))
        assertEquals("auto", resolveSenseVoiceLanguage("fr"))
    }

    @Test
    fun `SttEngine 분기와 유휴 풀 키 및 오프라인 설정이 일치한다`() {
        val nemotron = CATALOG.first { it.id == NEMOTRON_MODEL_ID }
        val cohere = CATALOG.first { it.id == COHERE_NANO_MODEL_ID }
        val senseVoice = CATALOG.first { it.id == SENSE_VOICE_MODEL_ID }

        assertEquals(SpeechBackendKind.ONLINE_STREAMING, speechBackendKindFor(nemotron))
        assertEquals(SpeechBackendKind.OFFLINE_UTTERANCE, speechBackendKindFor(cohere))
        assertEquals(SpeechBackendKind.OFFLINE_UTTERANCE, speechBackendKindFor(senseVoice))

        assertEquals(SttPoolKey(NEMOTRON_MODEL_ID, SttEngine.ONLINE_NEMOTRON, ""), sttPoolKey(nemotron, "ko", "ko"))
        assertEquals(SttPoolKey(NEMOTRON_MODEL_ID, SttEngine.ONLINE_NEMOTRON, ""), sttPoolKey(nemotron, "en", "ko"))
        assertEquals(SttPoolKey(COHERE_NANO_MODEL_ID, SttEngine.OFFLINE_COHERE, "ko"), sttPoolKey(cohere, "", "ko"))
        assertEquals(SttPoolKey(COHERE_NANO_MODEL_ID, SttEngine.OFFLINE_COHERE, "en"), sttPoolKey(cohere, "en-US", "ko"))
        assertEquals(SttPoolKey(SENSE_VOICE_MODEL_ID, SttEngine.OFFLINE_SENSE_VOICE, "auto"), sttPoolKey(senseVoice, "", "ko"))
        assertEquals(SttPoolKey(SENSE_VOICE_MODEL_ID, SttEngine.OFFLINE_SENSE_VOICE, "ja"), sttPoolKey(senseVoice, "ja-JP", "ko"))

        val dir = java.io.File("/models/test")
        val cohereCfg = offlineRecognizerConfig(cohere, dir, "ko")
        assertEquals(2, cohereCfg.modelConfig.numThreads)
        assertEquals(dir.resolve("tokens.txt").path, cohereCfg.modelConfig.tokens)
        assertEquals(dir.resolve("encoder.onnx").path, cohereCfg.modelConfig.cohereTranscribe.encoder)
        assertEquals(dir.resolve("decoder.onnx").path, cohereCfg.modelConfig.cohereTranscribe.decoder)
        assertEquals("ko", cohereCfg.modelConfig.cohereTranscribe.language)
        assertTrue(cohereCfg.modelConfig.cohereTranscribe.usePunct)
        assertTrue(cohereCfg.modelConfig.cohereTranscribe.useItn)

        val senseCfg = offlineRecognizerConfig(senseVoice, dir, "auto")
        assertEquals(2, senseCfg.modelConfig.numThreads)
        assertEquals(dir.resolve("tokens.txt").path, senseCfg.modelConfig.tokens)
        assertEquals(dir.resolve("model.int8.onnx").path, senseCfg.modelConfig.senseVoice.model)
        assertEquals("auto", senseCfg.modelConfig.senseVoice.language)
        assertTrue(senseCfg.modelConfig.senseVoice.useInverseTextNormalization)

        val rejected = runCatching { offlineRecognizerConfig(nemotron, dir, "ko") }
        assertTrue(rejected.isFailure)

        // 신규 6대 STT 엔진(Qwen3-ASR, Whisper small/turbo, Nemotron 변형) config·옵션 반영 검증
        val qwen = CATALOG.first { it.id == QWEN3_ASR_06B_MODEL_ID }
        val whisperSmall = CATALOG.first { it.id == WHISPER_SMALL_MODEL_ID }
        val whisperTurbo = CATALOG.first { it.id == WHISPER_TURBO_MODEL_ID }
        val nemotron160 = CATALOG.first { it.id == NEMOTRON_160MS_MODEL_ID }
        assertEquals(SpeechBackendKind.OFFLINE_UTTERANCE, speechBackendKindFor(qwen))
        assertEquals(SpeechBackendKind.OFFLINE_UTTERANCE, speechBackendKindFor(whisperSmall))
        assertEquals(SpeechBackendKind.OFFLINE_UTTERANCE, speechBackendKindFor(whisperTurbo))
        assertEquals(SpeechBackendKind.ONLINE_STREAMING, speechBackendKindFor(nemotron160))

        val customSettings = Settings(
            stt = Backend.ON_DEVICE, llm = Backend.ON_DEVICE,
            egressPolicy = EgressPolicy.DEVICE_ONLY,
            allowModelDownloadInDeviceOnly = false,
            allowLoopbackMcpInDeviceOnly = false,
            visibleCalendarIds = emptyList(),
            useCalendarContextForSummary = false,
            sessionIdleReminderMs = 0L,
            audioRetention = AudioRetention.DELETE_AFTER_TRANSCRIBE,
            sttFallbacks = emptyList(), llmFallbacks = emptyList(),
            speechLanguage = "", terms = emptyList(), replacements = emptyList(),
            cloudStt = CloudStt.GEMINI, cloudLlm = CloudLlm.GEMINI, cloudSttModel = "", cloudLlmModel = "",
            cloudSttModels = emptyMap(), cloudLlmModels = emptyMap(),
            customLlmUrl = "", customLlmModel = "", customLlmHeaders = emptyList(), widgetInputSource = "",
            buttonToggleSource = "omi", acpAgentId = "", acpCustomCommand = "", acpCustomArgs = emptyList(),
            serverUrl = "", servers = emptyList(),
            onDeviceSttModel = "", tinyasrThreads = 0.toUByte(), onDeviceLlmModel = "",
            modelOptions = OnDeviceModelOptions(
                tinyasr = TinyAsrOptions(language = "", threads = 0.toUByte()),
                cohere = CohereOptions(language = "ja", usePunct = false, useItn = false, threads = 3.toUByte()),
                senseVoice = SenseVoiceOptions(language = "ko", useItn = false, threads = 4.toUByte()),
                whisper = WhisperOptions(language = "en", threads = 3.toUByte()),
                qwenAsr = QwenAsrOptions(language = "ko", chunkSeconds = 12.toUByte(), threads = 4.toUByte(), hotwords = "Weft,Omi"),
                nemotron = NemotronOptions(latencyMs = 160.toUShort(), threads = 3.toUByte()),
                llm = LocalLlmOptions(threads = 0.toUByte(), disableThinking = true, useGpu = true, contextSize = 8192u),
            ),
            diarizationEnabled = true, diarizationEmbeddingModel = "campplus",
            diarizationThreshold = 0.5f, diarizationMaxSpeakers = 0.toUByte(), diarizationThreads = 0.toUByte(),
            vaultFolder = "", notePathRule = "", dailyPathRule = "", dailyNotes = true, savedDeviceId = "", savedDeviceName = "", recordingPaused = false,
            buttonSingleTap = ButtonAction.ASK, buttonDoubleTap = ButtonAction.SAVE_CONVERSATION, mcpEnabled = false, appLanguage = "",
            notifyBattery = true, notifyTaskReminders = true, notifyProcessing = true, exactTaskReminders = false,
            captureBleSession = false, rationaleShown = false, batteryPromptShown = false, llmPrices = emptyMap(),
        )

        val cohereOptKey = sttPoolKey(cohere, "", "ko", customSettings)
        val cohereOptCfg = offlineRecognizerConfig(cohere, dir, cohereOptKey)
        assertEquals("ja", cohereOptCfg.modelConfig.cohereTranscribe.language)
        assertFalse(cohereOptCfg.modelConfig.cohereTranscribe.usePunct)
        assertFalse(cohereOptCfg.modelConfig.cohereTranscribe.useItn)
        assertEquals(3, cohereOptCfg.modelConfig.numThreads)

        val senseOptKey = sttPoolKey(senseVoice, "", "en", customSettings)
        val senseOptCfg = offlineRecognizerConfig(senseVoice, dir, senseOptKey)
        assertEquals("ko", senseOptCfg.modelConfig.senseVoice.language)
        assertFalse(senseOptCfg.modelConfig.senseVoice.useInverseTextNormalization)
        assertEquals(4, senseOptCfg.modelConfig.numThreads)

        val qwenKey = sttPoolKey(qwen, "", "en", customSettings)
        assertEquals(12, qwenKey.chunkSeconds)
        assertEquals("ko", qwenKey.language)
        assertEquals("Weft,Omi", qwenKey.hotwords)
        assertEquals(4, qwenKey.threads)
        val qwenCfg = offlineRecognizerConfig(qwen, dir, qwenKey)
        assertEquals(dir.resolve("conv_frontend.onnx").path, qwenCfg.modelConfig.qwen3Asr.convFrontend)
        assertEquals(dir.resolve("encoder.int8.onnx").path, qwenCfg.modelConfig.qwen3Asr.encoder)
        assertEquals(dir.resolve("decoder.int8.onnx").path, qwenCfg.modelConfig.qwen3Asr.decoder)
        assertEquals(dir.resolve("tokenizer").path, qwenCfg.modelConfig.qwen3Asr.tokenizer)
        assertEquals("Weft,Omi", qwenCfg.modelConfig.qwen3Asr.hotwords)
        assertEquals(4, qwenCfg.modelConfig.numThreads)

        val whisperSmallKey = sttPoolKey(whisperSmall, "", "ko", customSettings)
        val whisperSmallCfg = offlineRecognizerConfig(whisperSmall, dir, whisperSmallKey)
        assertEquals(dir.resolve("small-encoder.int8.onnx").path, whisperSmallCfg.modelConfig.whisper.encoder)
        assertEquals(dir.resolve("small-decoder.int8.onnx").path, whisperSmallCfg.modelConfig.whisper.decoder)
        assertEquals(dir.resolve("small-tokens.txt").path, whisperSmallCfg.modelConfig.tokens)
        assertEquals("en", whisperSmallCfg.modelConfig.whisper.language)
        assertEquals(3, whisperSmallCfg.modelConfig.numThreads)

        val whisperTurboKey = sttPoolKey(whisperTurbo, "auto", "ko", null)
        val whisperTurboCfg = offlineRecognizerConfig(whisperTurbo, dir, whisperTurboKey)
        assertEquals(dir.resolve("turbo-encoder.int8.onnx").path, whisperTurboCfg.modelConfig.whisper.encoder)
        assertEquals(dir.resolve("turbo-decoder.int8.onnx").path, whisperTurboCfg.modelConfig.whisper.decoder)
        assertEquals(dir.resolve("turbo-tokens.txt").path, whisperTurboCfg.modelConfig.tokens)
        assertEquals("", whisperTurboCfg.modelConfig.whisper.language)

        val nemotronOptKey = sttPoolKey(nemotron160, "ko", "ko", customSettings)
        assertEquals(3, nemotronOptKey.threads)
        assertEquals("", nemotronOptKey.language)
    }

    @Test
    fun `KeyedIdlePool clear와 SpeechStream OOM 콜백이 유휴 자원을 즉시 해제한다`() = runBlocking {
        val log = LinkedBlockingQueue<String>()
        val pool = KeyedIdlePool<String, String>(this, 60_000) { log += "close $it" }
        val lease = pool.acquire("m") { "m".also { log += "open $it" } }
        lease.close()
        pool.clear()
        assertEquals(listOf("open m", "close m"), log.toList())

        var oomNotified = 0
        val oomEngine = FakeEngine().apply { error = OutOfMemoryError() }
        val oomStream = SpeechStream(oomEngine, sink, onOutOfMemory = { oomNotified++ })
        oomStream.start()
        val chunk = ByteArray(3_200) { 1 }
        oomStream.feed(chunk, T0)
        assertEquals("failed recognizer: OutOfMemoryError", next())
        assertEquals(1, oomNotified)
        assertTrue(oomEngine.closed.await(5, TimeUnit.SECONDS))
    }

    @Test
    fun `Qwen VAD 청킹 시뮬레이션은 maxUtteranceSamples 주기로 조각을 분할한다`() {
        val customStream = SpeechStream(engine, sink, maxUtteranceSamples = 5 * SpeechStream.RATE)
        customStream.start()
        val loudChunk = ByteArray(3_200) { 1 }
        repeat(120) { customStream.feed(loudChunk, T0 + it * 100L) }
        customStream.finish()
        assertSegment(0, 5_000)
        assertSegment(5_000, 10_000)
        assertSegment(10_000, 12_000)
        assertEquals("finished", generateSequence { next() }.first { it != "ready" })
    }

    @Test
    fun `모델별 fragile 검증 파일 선택이 기존 Nemotron 계약을 유지하고 오프라인 모델을 일반화한다`() {
        val nemotron = CATALOG.first { it.id == NEMOTRON_MODEL_ID }
        val cohere = CATALOG.first { it.id == COHERE_NANO_MODEL_ID }
        val senseVoice = CATALOG.first { it.id == SENSE_VOICE_MODEL_ID }

        assertEquals(
            mapOf(
                "silero_vad.onnx" to VAD.sha256,
                "tokens.txt" to "729cc103155bafa785f9cd45746cd41cabe97eab7182fc04d594129587958f8a",
            ),
            fragileFilesFor(nemotron),
        )
        assertEquals(
            setOf("encoder.onnx", "decoder.onnx", "tokens.txt", "silero_vad.onnx"),
            fragileFilesFor(cohere).keys,
        )
        assertEquals(
            setOf("tokens.txt", "silero_vad.onnx"),
            fragileFilesFor(senseVoice).keys,
        )

        // 합성 모델로 누락·변조·정상 판정을 확인한다.
        val goodBytes = "ok-tokens".toByteArray()
        val goodSha = MessageDigest.getInstance("SHA-256").digest(goodBytes).toHex()
        val smallModel = CatalogModel(
            id = "synthetic-offline",
            kind = ModelKind.STT,
            name = "Synthetic",
            recommended = false,
            files = listOf(RemoteFile("https://example.com/tokens.txt", goodBytes.size.toLong(), goodSha)),
            memoryBytes = 1_000,
            sttEngine = SttEngine.OFFLINE_SENSE_VOICE,
        )
        val tmp = Files.createTempDirectory("fragile-test").toFile()
        try {
            assertFalse(fragileFilesIntact(tmp, smallModel))
            tmp.resolve("tokens.txt").writeBytes("corrupted".toByteArray())
            assertFalse(fragileFilesIntact(tmp, smallModel))
            tmp.resolve("tokens.txt").writeBytes(goodBytes)
            assertTrue(fragileFilesIntact(tmp, smallModel))
        } finally {
            tmp.deleteRecursively()
        }
    }

    @Test
    fun `UtteranceBuffer 상한을 지키고 종료·재설정 시 즉시 비운다`() {
        val buf = UtteranceBuffer(maxSamples = 10)
        buf.append(floatArrayOf(1f, 2f, 3f, 4f))
        buf.append(floatArrayOf(5f, 6f, 7f, 8f, 9f, 10f, 11f, 12f))
        assertEquals(10, buf.size)
        val drained = buf.drain()
        assertArrayEquals(FloatArray(10) { (it + 1).toFloat() }, drained, 0f)
        assertEquals(0, buf.size)
        assertEquals(0, buf.drain().size)

        buf.append(floatArrayOf(9f, 8f))
        buf.clear()
        assertEquals(0, buf.size)
    }

    @Test
    fun `오프라인 발화 엔진은 중간 자막 없이 발화 종료 시 Segment를 방출하고 닫을 때 해제한다`() {
        var loud = 0
        var quiet = 0
        var speaking = false
        val partials = LinkedBlockingQueue<String>()
        val segments = LinkedBlockingQueue<String>()
        val done = CountDownLatch(1)
        val decodedLengths = LinkedBlockingQueue<Int>()
        var resetCount = 0
        var released = false

        val offlineSink = object : SttSinkHandleInterface {
            override fun ready() = Unit
            override fun overloaded() = Unit
            override fun partial(text: String) {
                partials += text
            }
            override fun finished() = done.countDown()
            override fun failed(reason: String) {
                segments += "failed $reason"
                done.countDown()
            }
            override fun segment(text: String, startAt: Long, endAt: Long) {
                segments += "$text ${startAt - T0} ${endAt - T0}"
            }
            override fun segmentWithSpeaker(text: String, startAt: Long, endAt: Long, speakerId: Long) {
                segment(text, startAt, endAt)
            }
        }
        val offlineEngine = OfflineSpeechCore(
            detectSpeech = { window ->
                if (window[0] != 0f) {
                    loud += window.size
                    quiet = 0
                    if (loud > SpeechStream.MIN_SPEECH) speaking = true
                } else {
                    loud = 0
                    quiet += window.size
                    if (quiet >= SpeechStream.MIN_SILENCE) speaking = false
                }
                speaking
            },
            decodeAudio = { audio ->
                decodedLengths += audio.size
                "안녕 hello"
            },
            resetVad = {
                speaking = false
                loud = 0
                resetCount++
            },
            releaseResources = { released = true },
        )
        val offlineStream = SpeechStream(offlineEngine, offlineSink)
        offlineStream.start()
        val loudChunk = ByteArray(3_200) { 1 }
        val quietChunk = ByteArray(3_200) { 0 }
        var at = 0L
        repeat(10) { offlineStream.feed(quietChunk, T0 + at); at += 100 }
        repeat(15) { offlineStream.feed(loudChunk, T0 + at); at += 100 }
        repeat(10) { offlineStream.feed(quietChunk, T0 + at); at += 100 }
        offlineStream.finish()

        assertTrue(done.await(5, TimeUnit.SECONDS))
        assertTrue(released)
        assertEquals(0, offlineEngine.buffer.size)
        assertTrue("오프라인 엔진은 중간 partial을 내지 않는다", partials.isEmpty())
        assertEquals(1, decodedLengths.size)
        assertTrue(decodedLengths.peek()!! > SpeechStream.RATE)
        val emitted = segments.poll()!!
        val parts = emitted.split(' ')
        assertEquals("안녕", parts[0])
        assertEquals("hello", parts[1])
        assertTrue(parts[2].toLong() in 800..1_050)
        assertTrue(parts[3].toLong() in 2_450..2_550)
        assertEquals(0, resetCount)
    }

    @Test
    fun `KeyedIdlePool은 엔진·언어 전환 시 기존 인식기를 즉시 내린다`() = runBlocking {
        val log = LinkedBlockingQueue<String>()
        val pool = KeyedIdlePool<SttPoolKey, String>(this, 200) { log += "close $it" }

        val onlineKey = SttPoolKey(NEMOTRON_MODEL_ID, SttEngine.ONLINE_NEMOTRON, "")
        val cohereKo = SttPoolKey(COHERE_NANO_MODEL_ID, SttEngine.OFFLINE_COHERE, "ko")
        val cohereEn = SttPoolKey(COHERE_NANO_MODEL_ID, SttEngine.OFFLINE_COHERE, "en")

        val l1 = pool.acquire(onlineKey) { "online".also { log += "open $it" } }
        l1.close()
        // 쉬고 있는 온라인 인식기는 오프라인 전환 시 바로 해제된다.
        val l2 = pool.acquire(cohereKo) { "cohere-ko".also { log += "open $it" } }
        assertEquals(listOf("open online", "close online", "open cohere-ko"), log.toList())
        // 사용 중인 Cohere(ko)를 둔 채 영어로 바꾸면 기존 것은 반환 시점에 해제된다.
        val l3 = pool.acquire(cohereEn) { "cohere-en".also { log += "open $it" } }
        assertEquals(listOf("open online", "close online", "open cohere-ko", "open cohere-en"), log.toList())
        l2.close()
        assertEquals("close cohere-ko", log.last())
        l3.close()
        delay(260)
        assertEquals("close cohere-en", log.last())
    }

    @Test
    fun `startSpeechStream은 start 또는 ready 예외 시 engine을 닫고 원래 예외를 전파한다`() {
        val boom = IllegalStateException("start failed")
        val closeBoom = IllegalStateException("close failed")
        val thrown = runCatching {
            startSpeechStream(engine, sink) { throw boom }
        }.exceptionOrNull()
        assertEquals(boom, thrown)
        assertEquals(0, engine.closed.count)
        assertEquals("ready", events.poll())

        val failingCloseEngine = object : SpeechEngine by FakeEngine() {
            var closeCalls = 0
            override fun close() {
                closeCalls++
                throw closeBoom
            }
        }
        val suppressedThrown = runCatching {
            startSpeechStream(failingCloseEngine, sink) { throw boom }
        }.exceptionOrNull()
        assertEquals(boom, suppressedThrown)
        assertEquals(1, failingCloseEngine.closeCalls)
        assertEquals(listOf(closeBoom), suppressedThrown?.suppressed?.toList())

        val readyEngine = FakeEngine()
        val readyBoom = IllegalStateException("ready failed")
        val failingSink = object : SttSinkHandleInterface by sink {
            override fun ready() = throw readyBoom
        }
        var startCalled = false
        val readyThrown = runCatching {
            startSpeechStream(readyEngine, failingSink) { startCalled = true }
        }.exceptionOrNull()
        assertEquals(readyBoom, readyThrown)
        assertFalse(startCalled)
        assertEquals(0, readyEngine.closed.count)
    }

    @Test
    fun `DiarizingSpeechEngine은 배정된 speakerId를 segmentWithSpeaker로 전달한다`() {
        val captured = LinkedBlockingQueue<Triple<String, Long, Long>>()
        val done = CountDownLatch(1)
        val speakerSink = object : SttSinkHandleInterface {
            override fun ready() = Unit
            override fun overloaded() = Unit
            override fun partial(text: String) = Unit
            override fun finished() = done.countDown()
            override fun failed(reason: String) = done.countDown()
            override fun segment(text: String, startAt: Long, endAt: Long) {
                captured += Triple(text, 0L, endAt - startAt)
            }
            override fun segmentWithSpeaker(text: String, startAt: Long, endAt: Long, speakerId: Long) {
                captured += Triple(text, speakerId, endAt - startAt)
            }
        }
        val diarizing = DiarizingSpeechEngine(FakeEngine()) { audio, seg ->
            assertTrue(audio.isNotEmpty())
            assertEquals("말", seg.text)
            2L
        }
        val s = SpeechStream(diarizing, speakerSink)
        s.start()
        val loud = ByteArray(3_200) { 1 }
        val quiet = ByteArray(3_200) { 0 }
        var at = 0L
        repeat(5) { s.feed(quiet, T0 + at); at += 100 }
        repeat(10) { s.feed(loud, T0 + at); at += 100 }
        repeat(10) { s.feed(quiet, T0 + at); at += 100 }
        s.finish()
        assertTrue(done.await(5, TimeUnit.SECONDS))
        val emitted = captured.poll()
        assertEquals("말", emitted?.first)
        assertEquals(2L, emitted?.second)
    }
}
