package org.libreomi.app.inference

import java.io.File
import java.net.Proxy
import java.net.ProxySelector
import java.net.SocketAddress
import java.net.URI
import java.nio.file.Files
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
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
import uniffi.weft.InferenceFailure
import uniffi.weft.LocalLlmOptions
import uniffi.weft.NemotronOptions
import uniffi.weft.OnDeviceModelOptions
import uniffi.weft.QwenAsrOptions
import uniffi.weft.Segment
import uniffi.weft.SenseVoiceOptions
import uniffi.weft.Settings
import uniffi.weft.SpeakerTurn
import uniffi.weft.TinyAsrOptions
import uniffi.weft.WhisperOptions

class SherpaDiarizerTest {
    private val root = Files.createTempDirectory("diarizer-test").toFile()

    @After
    fun tearDown() {
        root.deleteRecursively()
    }

    private fun testSettings(
        enabled: Boolean = true,
        embedding: String = "campplus",
        threshold: Float = 0.5f,
        maxSpeakers: UByte = 0u,
        threads: UByte = 0u,
        egressPolicy: EgressPolicy = EgressPolicy.DEVICE_ONLY,
    ) = Settings(
        stt = Backend.ON_DEVICE,
        llm = Backend.ON_DEVICE,
        egressPolicy = egressPolicy,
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
        onDeviceLlmModel = "",
        modelOptions = OnDeviceModelOptions(
            tinyasr = TinyAsrOptions(language = "", threads = 0u),
            cohere = CohereOptions(language = "", usePunct = true, useItn = true, threads = 0u),
            senseVoice = SenseVoiceOptions(language = "", useItn = true, threads = 0u),
            whisper = WhisperOptions(language = "", threads = 0u),
            qwenAsr = QwenAsrOptions(language = "", chunkSeconds = 25u, threads = 0u, hotwords = ""),
            nemotron = NemotronOptions(latencyMs = 560u, threads = 0u),
            llm = LocalLlmOptions(threads = 0u, disableThinking = true, useGpu = true, contextSize = 8192u),
        ),
        diarizationEnabled = enabled,
        diarizationEmbeddingModel = embedding,
        diarizationThreshold = threshold,
        diarizationMaxSpeakers = maxSpeakers,
        diarizationThreads = threads,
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

    private fun segment(
        text: String,
        start: Double = 0.0,
        end: Double = 0.0,
        startAt: Long? = null,
        endAt: Long? = null,
        speakerId: Long = 0L,
    ) = Segment(
        text = text,
        speakerId = speakerId,
        start = start,
        end = end,
        isUser = false,
        startAt = startAt,
        endAt = endAt,
        rawText = null,
        userEdited = false,
    )

    private fun installFakeDiarizationModels(embeddingId: String = DIARIZATION_CAMPPLUS_ID) {
        val segModel = DIARIZATION_CATALOG.first { it.id == DIARIZATION_PYANNOTE_ID }
        val segDir = root.resolve(segModel.id).apply { mkdirs() }
        // buildDiarizationConfig 테스트는 실제 파일 해시를 쓰므로 손상 검사는 resolveDiarizationModelPaths에서 별도 확인한다.
        val segFile = segDir.resolve(segModel.installs.keys.single())
        segFile.writeBytes(ByteArray(segModel.installs.values.single().toInt()))

        val embModel = DIARIZATION_CATALOG.first { it.id == embeddingId }
        val embDir = root.resolve(embModel.id).apply { mkdirs() }
        embDir.resolve(embModel.installs.keys.single())
            .writeBytes(ByteArray(1))
        // 크기 검사를 통과하도록 Sparse 파일 생성
        java.io.RandomAccessFile(embDir.resolve(embModel.installs.keys.single()), "rw").use { raf ->
            raf.setLength(embModel.installs.values.single())
        }
    }

    @Test
    fun `공용 화자 구분 설정과 임베딩 정규화가 sherpa-onnx config에 반영된다`() {
        val fakeSeg = File(root, "pyannote.onnx")
        val fakeEmb = File(root, "campplus.onnx")
        val paths = DiarizationModelPaths(fakeSeg, fakeEmb, "campplus", 300_000_000)

        val autoCfg = buildDiarizationConfig(paths, testSettings(threshold = 0.65f, maxSpeakers = 0u, threads = 0u))
        assertEquals(fakeSeg.path, autoCfg.segmentation.pyannote.model)
        assertEquals(DEFAULT_DIARIZATION_THREADS, autoCfg.segmentation.numThreads)
        assertEquals(fakeEmb.path, autoCfg.embedding.model)
        assertEquals(DEFAULT_DIARIZATION_THREADS, autoCfg.embedding.numThreads)
        assertEquals(-1, autoCfg.clustering.numClusters)
        assertEquals(0.65f, autoCfg.clustering.threshold, 1e-4f)

        val fixedCfg = buildDiarizationConfig(paths, testSettings(threshold = 9.0f, maxSpeakers = 3u, threads = 4u))
        assertEquals(4, fixedCfg.segmentation.numThreads)
        assertEquals(4, fixedCfg.embedding.numThreads)
        assertEquals(3, fixedCfg.clustering.numClusters)
        assertEquals(1.5f, fixedCfg.clustering.threshold, 1e-4f)

        assertEquals(DIARIZATION_CAMPPLUS_ID, diarizationEmbeddingModelId("campplus"))
        assertEquals(DIARIZATION_CAMPPLUS_ID, diarizationEmbeddingModelId("unknown"))
        assertEquals(DIARIZATION_TITANET_ID, diarizationEmbeddingModelId("TiTaNeT"))
    }

    @Test
    fun `코어 FFI 겹침 매핑으로 절대·상대·혼합 시각 세그먼트에 speakerId가 부여된다`() {
        val turns = listOf(
            SpeakerTurn(startMs = 0, endMs = 1_200, speakerId = 0),
            SpeakerTurn(startMs = 1_200, endMs = 3_000, speakerId = 1),
        )
        val absSegments = listOf(
            segment("첫 발화", startAt = 10_000, endAt = 11_000, speakerId = 9),
            segment("둘째 발화", startAt = 11_300, endAt = 12_800, speakerId = 9),
        )
        val mappedAbs = mapSpeakersWithCoreFfi(absSegments, turns, startedAtMs = 10_000)
        assertEquals(listOf(0L, 1L), mappedAbs.map { it.speakerId })

        val relSegments = listOf(
            segment("상대 첫 발화", start = 0.0, end = 1.1, speakerId = 7),
            segment("상대 둘째 발화", start = 1.3, end = 2.9, speakerId = 7),
        )
        val mappedRel = mapSpeakersWithCoreFfi(relSegments, turns)
        assertEquals(listOf(0L, 1L), mappedRel.map { it.speakerId })

        val mixed = listOf(absSegments[1], relSegments[0])
        val mappedMixed = mapSpeakersWithCoreFfi(mixed, turns, startedAtMs = 10_000)
        assertEquals(listOf(1L, 0L), mappedMixed.map { it.speakerId })
    }

    @Test
    fun `미설치·비활성 시 오류 없이 건너뛰고 DeviceOnly에서 외부 네트워크 연결은 0회다`() = runBlocking {
        val networkAttempts = AtomicInteger(0)
        val previousSelector = ProxySelector.getDefault()
        ProxySelector.setDefault(object : ProxySelector() {
            override fun select(uri: URI?): List<Proxy> {
                networkAttempts.incrementAndGet()
                error("unexpected network access: $uri")
            }

            override fun connectFailed(uri: URI?, sa: SocketAddress?, ioe: java.io.IOException?) = Unit
        })
        try {
            val openCount = AtomicInteger(0)
            val diarizer = SherpaDiarizer(
                root = root,
                freeMemory = { Long.MAX_VALUE },
                scope = this,
                factory = {
                    openCount.incrementAndGet()
                    error("should not open when model is missing or disabled")
                },
            )
            val sampleSegments = listOf(segment("안녕", start = 0.0, end = 1.0, speakerId = 3))
            val audio = FloatArray(SpeechStream.RATE) { 0.1f }

            assertNull(resolveDiarizationModelPaths(root, "campplus"))
            val skippedMissing = diarizer.diarize(audio, sampleSegments, QWEN3_ASR_06B_MODEL_ID, testSettings())
            assertEquals(sampleSegments, skippedMissing)

            val skippedDisabled = diarizer.diarize(
                audio,
                sampleSegments,
                TINYASR_MODEL_ID,
                testSettings(enabled = false),
            )
            assertEquals(sampleSegments, skippedDisabled)

            assertEquals(0, openCount.get())
            assertEquals(0, networkAttempts.get())
        } finally {
            ProxySelector.setDefault(previousSelector)
        }
    }

    @Test
    fun `손상된 pyannote 파일은 거부하고 정상 실행·임베딩 전환·OOM Retryable 및 풀 해제를 보장한다`() = runBlocking {
        installFakeDiarizationModels()
        // 더미 바이트는 SHA-256 불일치로 거부돼야 한다.
        assertNull(resolveDiarizationModelPaths(root, "campplus"))

        val opened = mutableListOf<String>()
        val closed = mutableListOf<String>()
        var failWithOom = false
        var currentFree = Long.MAX_VALUE
        val fakePaths: (File, String) -> DiarizationModelPaths? = { _, raw ->
            val key = if (raw.equals("titanet", ignoreCase = true)) "titanet" else "campplus"
            DiarizationModelPaths(File(root, "seg.onnx"), File(root, "$key.onnx"), key, 300_000_000)
        }
        val diarizer = SherpaDiarizer(
            root = root,
            freeMemory = { currentFree },
            scope = this,
            factory = { cfg ->
                val tag = File(cfg.embedding.model).nameWithoutExtension
                opened += tag
                object : DiarizationSession {
                    override fun process(samples: FloatArray): List<SpeakerTurn> {
                        if (failWithOom) throw OutOfMemoryError("boom")
                        return listOf(
                            SpeakerTurn(0, 1_000, 0),
                            SpeakerTurn(1_000, 2_000, 1),
                        )
                    }

                    override fun close() {
                        closed += tag
                    }
                }
            },
            idleMs = 150,
            pathsResolver = fakePaths,
        )
        val audio = FloatArray(SpeechStream.RATE * 2) { 0.1f }
        val segs = listOf(
            segment("첫째", start = 0.0, end = 0.9, speakerId = 9),
            segment("둘째", start = 1.1, end = 2.0, speakerId = 9),
        )

        // 1) campplus 첫 실행 & 동일 키 재사용
        assertEquals(listOf(0L, 1L), diarizer.diarize(audio, segs, QWEN3_ASR_06B_MODEL_ID, testSettings(embedding = "campplus")).map { it.speakerId })
        assertEquals(listOf(0L, 1L), diarizer.diarize(audio, segs, WHISPER_SMALL_MODEL_ID, testSettings(embedding = "campplus")).map { it.speakerId })
        assertEquals(listOf("campplus"), opened)
        assertTrue(closed.isEmpty())

        // 2) titanet 전환 시 기존 campplus 즉시 해제
        assertEquals(listOf(0L, 1L), diarizer.diarize(audio, segs, SENSE_VOICE_MODEL_ID, testSettings(embedding = "titanet")).map { it.speakerId })
        assertEquals(listOf("campplus", "titanet"), opened)
        assertEquals(listOf("campplus"), closed)

        // 3) OOM 발생 시 Retryable 예외 변환 및 풀 비우기
        failWithOom = true
        val oomErr = runCatching {
            diarizer.diarize(audio, segs, COHERE_NANO_MODEL_ID, testSettings(embedding = "titanet"))
        }.exceptionOrNull()
        assertTrue(oomErr is InferenceFailure.Retryable)
        assertEquals("diarization: out of memory", (oomErr as InferenceFailure.Retryable).reason)
        assertEquals(listOf("campplus", "titanet"), closed)

        // 4) 메모리 부족 시 열기 전에 Retryable 반환
        failWithOom = false
        currentFree = 100L
        val memErr = runCatching {
            diarizer.diarize(audio, segs, NEMOTRON_MODEL_ID, testSettings(embedding = "campplus"))
        }.exceptionOrNull()
        assertTrue(memErr is InferenceFailure.Retryable)
        assertEquals("diarization: not enough memory", (memErr as InferenceFailure.Retryable).reason)
        assertEquals(listOf("campplus", "titanet"), opened)

        // 5) 유휴 시간 후 해제 확인
        currentFree = Long.MAX_VALUE
        diarizer.diarize(audio, segs, TINYASR_MODEL_ID, testSettings(embedding = "campplus"))
        delay(220)
        assertEquals(listOf("campplus", "titanet", "campplus"), closed)
        assertNotNull(DIARIZATION_CATALOG.firstOrNull { it.id == DIARIZATION_CAMPPLUS_ID })
    }

    @Test
    fun `DiarizingSpeechEngine은 세션 컨텍스트를 누적해 다화자 A-B-A를 유지하고 상한·종료 시 정리한다`() {
        val capturedLengths = mutableListOf<Int>()
        val capturedTexts = mutableListOf<String>()
        val capturedStarts = mutableListOf<Double>()
        var nextText = "발화 A1"
        var delegateClosed = false
        val delegate = object : SpeechEngine {
            override fun isSpeech(window: FloatArray) = true
            override fun accept(samples: FloatArray) = "중간"
            override fun endUtterance() = nextText
            override fun resetSpeech() = Unit
            override fun close() {
                delegateClosed = true
            }
        }
        val wrapped = DiarizingSpeechEngine(
            delegate = delegate,
            maxBufferSamples = 4096,
            maxContextSamples = 3072,
            anchorSamples = 1024,
        ) { contextAudio, seg ->
            capturedLengths.add(contextAudio.size)
            capturedTexts.add(seg.text)
            capturedStarts.add(seg.start)
            // 컨텍스트 앞쪽 화자(A)와 뒷쪽 화자(B)를 구분하는 간이 판정.
            val segMid = ((seg.start + seg.end) / 2.0 * SpeechStream.RATE).toInt()
                .coerceIn(0, contextAudio.lastIndex)
            if (contextAudio[segMid] > 0.5f) 1L else 0L
        }
        // 발화 1 (A: 0.2f, 512)
        wrapped.accept(FloatArray(512) { 0.2f })
        val r1 = wrapped.endUtteranceWithSpeaker()
        // 발화 2 (B: 0.8f, 512) -> 컨텍스트 1024 (A+B 포함)
        nextText = "발화 B1"
        wrapped.accept(FloatArray(512) { 0.8f })
        val r2 = wrapped.endUtteranceWithSpeaker()
        // 발화 3 (A: 0.2f, 512) -> 컨텍스트 1536 (A+B+A 포함)
        nextText = "발화 A2"
        wrapped.accept(FloatArray(512) { 0.2f })
        val r3 = wrapped.endUtteranceWithSpeaker()
        assertEquals(listOf(0L, 1L, 0L), listOf(r1.speakerId, r2.speakerId, r3.speakerId))
        assertEquals(listOf(512, 1024, 1536), capturedLengths)
        assertEquals(listOf("발화 A1", "발화 B1", "발화 A2"), capturedTexts)
        assertTrue(capturedStarts[1] > capturedStarts[0])

        // 상한(3072) 초과 시 anchor(1024) + 현재 발화(2048)로 유계 유지.
        nextText = "긴 발화"
        wrapped.accept(FloatArray(2048) { 0.8f })
        val r4 = wrapped.endUtteranceWithSpeaker()
        assertEquals(1L, r4.speakerId)
        assertEquals(1024 + 2048, capturedLengths.last())

        // resetSpeech()는 세션 누적을 초기화한다.
        wrapped.resetSpeech()
        nextText = "새 세션"
        wrapped.accept(FloatArray(512) { 0.2f })
        wrapped.endUtteranceWithSpeaker()
        assertEquals(512, capturedLengths.last())

        wrapped.close()
        assertTrue(delegateClosed)
    }

    @Test
    fun `6대 온디바이스 STT 모델 전체가 공용 화자 구분 정책 대상이며 미설치 시 원본을 유지한다`() = runBlocking {
        // 주의: LocalInference는 LiteRT-LM(Java 25 바이트코드)을 참조하므로 JDK 17 JVM 테스트에서는
        // SherpaDiarizer와 코어 정책 함수를 직접 검증한다.
        val diarizer = SherpaDiarizer(root, { Long.MAX_VALUE }, this)
        val sample = listOf(segment("테스트", start = 0.0, end = 2.0, speakerId = 0))
        val audio = FloatArray(SpeechStream.RATE * 2) { 0.05f }
        for (modelId in listOf(
            TINYASR_MODEL_ID,
            SENSE_VOICE_MODEL_ID,
            COHERE_NANO_MODEL_ID,
            QWEN3_ASR_06B_MODEL_ID,
            WHISPER_SMALL_MODEL_ID,
            WHISPER_TURBO_MODEL_ID,
            NEMOTRON_MODEL_ID,
        )) {
            assertTrue(modelId, shouldDiarizeOnDevice(testSettings(enabled = true), modelId))
            assertEquals(sample, diarizer.diarize(audio, sample, modelId, testSettings(enabled = true)))
        }
        diarizer.clear()
        assertEquals("diarization: out of memory", InferenceFailure.Retryable("diarization: out of memory").reason)
    }

    @Test
    fun `readWav16kMonoPcm16는 유효 WAV와 홀수 청크를 파싱하고 비지원 포맷과 무음을 구분한다`() {
        fun makeWav(sampleRate: Int, channels: Int, bits: Int, pcmBytes: ByteArray, extraChunk: Boolean = false): File {
            val out = java.io.ByteArrayOutputStream()
            fun u16(v: Int) {
                out.write(v and 0xFF)
                out.write((v ushr 8) and 0xFF)
            }
            fun u32(v: Int) {
                u16(v and 0xFFFF)
                u16((v ushr 16) and 0xFFFF)
            }
            out.write("RIFF".toByteArray())
            u32(0)
            out.write("WAVE".toByteArray())
            if (extraChunk) {
                out.write("JUNK".toByteArray())
                u32(3)
                out.write(byteArrayOf(1, 2, 3, 0))
            }
            out.write("fmt ".toByteArray())
            u32(16)
            u16(1)
            u16(channels)
            u32(sampleRate)
            u32(sampleRate * channels * bits / 8)
            u16(channels * bits / 8)
            u16(bits)
            out.write("data".toByteArray())
            u32(pcmBytes.size)
            out.write(pcmBytes)
            val bytes = out.toByteArray()
            val total = bytes.size - 8
            bytes[4] = (total and 0xFF).toByte()
            bytes[5] = ((total ushr 8) and 0xFF).toByte()
            bytes[6] = ((total ushr 16) and 0xFF).toByte()
            bytes[7] = ((total ushr 24) and 0xFF).toByte()
            val f = File(root, "test-${sampleRate}-${channels}-${bits}-${pcmBytes.size}-${extraChunk}.wav")
            f.writeBytes(bytes)
            return f
        }

        val valid = makeWav(16_000, 1, 16, byteArrayOf(0x00, 0x40, 0x00, 0xC0.toByte()), extraChunk = true)
        val parsed = readWav16kMonoPcm16(valid)
        assertTrue(parsed is WavFloatReadResult.Audio)
        val samples = (parsed as WavFloatReadResult.Audio).samples
        assertEquals(2, samples.size)
        assertEquals(0.5f, samples[0], 1e-4f)
        assertEquals(-0.5f, samples[1], 1e-4f)

        assertEquals(WavFloatReadResult.Empty, readWav16kMonoPcm16(makeWav(16_000, 1, 16, ByteArray(0))))
        assertTrue(readWav16kMonoPcm16(makeWav(48_000, 1, 16, byteArrayOf(0, 0))) is WavFloatReadResult.Unsupported)
        assertTrue(readWav16kMonoPcm16(makeWav(16_000, 2, 16, byteArrayOf(0, 0, 0, 0))) is WavFloatReadResult.Unsupported)
        val nonRiff = File(root, "bad.wav").apply { writeText("not a wav") }
        assertTrue(readWav16kMonoPcm16(nonRiff) is WavFloatReadResult.Unsupported)
    }

    @Test
    fun `mapSpeakersWithCoreFfi는 비연속 화자 ID를 압축하되 단일 발화 조각의 타 화자 ID는 보존한다`() {
        val turns = listOf(
            SpeakerTurn(startMs = 0, endMs = 2_000, speakerId = 9),
            SpeakerTurn(startMs = 2_000, endMs = 4_000, speakerId = 2),
        )
        // 단일 조각이 두 번째 화자(원본 2 → 압축 1)에 겹쳐도 0으로 뭉개지지 않고 1로 유지돼야 한다.
        val singleSecond = listOf(segment("B", start = 2.0, end = 4.0, speakerId = 0))
        assertEquals(listOf(1L), mapSpeakersWithCoreFfi(singleSecond, turns).map { it.speakerId })

        // 단일 화자만 존재하는데 원본 ID가 1인 경우(Fold7 15494399 실측 재현) → 0(화자 1)으로 압축된다.
        val singleOnlyOne = listOf(SpeakerTurn(startMs = 0, endMs = 2_000, speakerId = 1))
        val twoSegs = listOf(
            segment("첫째", start = 0.0, end = 1.0, speakerId = 0),
            segment("둘째", start = 1.0, end = 2.0, speakerId = 0),
        )
        assertEquals(listOf(0L, 0L), mapSpeakersWithCoreFfi(twoSegs, singleOnlyOne).map { it.speakerId })
    }

    @Test
    fun `diarizeWavTurns는 비활성·미설치·미지원·무음·압축 결과를 구분한다`() = runBlocking {
        val wav = File(root, "sample.wav").apply {
            val pcm = ByteArray(640)
            val bytes = ByteArray(44 + pcm.size)
            "RIFF".toByteArray().copyInto(bytes, 0)
            val riffSize = 36 + pcm.size
            bytes[4] = (riffSize and 0xFF).toByte()
            bytes[5] = ((riffSize ushr 8) and 0xFF).toByte()
            "WAVEfmt ".toByteArray().copyInto(bytes, 8)
            bytes[16] = 16
            bytes[20] = 1
            bytes[22] = 1
            bytes[24] = (16_000 and 0xFF).toByte()
            bytes[25] = ((16_000 ushr 8) and 0xFF).toByte()
            bytes[28] = (32_000 and 0xFF).toByte()
            bytes[29] = ((32_000 ushr 8) and 0xFF).toByte()
            bytes[32] = 2
            bytes[34] = 16
            "data".toByteArray().copyInto(bytes, 36)
            bytes[40] = (pcm.size and 0xFF).toByte()
            bytes[41] = ((pcm.size ushr 8) and 0xFF).toByte()
            writeBytes(bytes)
        }
        val fakePaths = DiarizationModelPaths(
            segmentationFile = File(root, "seg.onnx"),
            embeddingFile = File(root, "emb.onnx"),
            embeddingKey = "campplus",
            memoryBytes = 1024L,
        )
        val diarizer = SherpaDiarizer(
            root = root,
            freeMemory = { Long.MAX_VALUE },
            scope = this,
            factory = DiarizationEngineFactory {
                object : DiarizationSession {
                    override fun process(samples: FloatArray) = listOf(
                        SpeakerTurn(startMs = 0, endMs = 10, speakerId = 9),
                        SpeakerTurn(startMs = 10, endMs = 20, speakerId = 2),
                    )
                    override fun close() = Unit
                }
            },
            pathsResolver = { _, _ -> fakePaths },
        )

        assertEquals(DiarizeWavResult.Disabled, diarizer.diarizeWavTurns(wav, SENSE_VOICE_MODEL_ID, testSettings(enabled = false)))
        val missingDiarizer = SherpaDiarizer(root, { Long.MAX_VALUE }, this, pathsResolver = { _, _ -> null })
        assertEquals(DiarizeWavResult.NotInstalled, missingDiarizer.diarizeWavTurns(wav, SENSE_VOICE_MODEL_ID, testSettings(enabled = true)))

        val badPath = File(root, "bad.m4a").apply { writeBytes(ByteArray(10)) }
        assertTrue(diarizer.diarizeWavTurns(badPath, SENSE_VOICE_MODEL_ID, testSettings()) is DiarizeWavResult.UnsupportedAudio)

        val ok = diarizer.diarizeWavTurns(wav, SENSE_VOICE_MODEL_ID, testSettings())
        assertTrue(ok is DiarizeWavResult.Turns)
        assertEquals(listOf(0L, 1L), (ok as DiarizeWavResult.Turns).turns.map { it.speakerId })
        val lowMem = readWav16kMonoPcm16(wav, freeMemoryBytes = 1_000L)
        assertTrue(lowMem is WavFloatReadResult.Unsupported)
        assertEquals("not enough memory", (lowMem as WavFloatReadResult.Unsupported).reason)
    }

    @Test
    fun `DiarizationCoordinator는 사전 정책·수동 오버라이드·조기 종료를 정확히 처리한다`() = runBlocking {
        val wav = File(root, "coord.wav").apply { writeBytes(ByteArray(44)) }
        var currentSettings = testSettings(enabled = false)
        var modelsPresent = false
        var runnerCalls = 0
        var lastEnabledSeen: Boolean? = null
        var appliedTurns: List<SpeakerTurn> = emptyList()
        val fakeConv = uniffi.weft.Conversation(
            id = "c1",
            createdAt = 10_000L,
            title = "t",
            summary = "",
            segments = listOf(
                Segment(
                    text = "a",
                    speakerId = 0L,
                    start = 0.0,
                    end = 2.0,
                    isUser = false,
                    startAt = 10_000L,
                    endAt = 12_000L,
                    rawText = null,
                    userEdited = false,
                ),
            ),
            source = uniffi.weft.Source.PHONE_MIC,
            sttBackend = Backend.ON_DEVICE,
            llmBackend = null,
            topics = emptyList(),
            fragment = false,
            speakerNames = emptyMap(),
        )
        val fakeInfo = uniffi.weft.RetainedAudioInfo(
            path = wav.path,
            durationMs = 2_000L,
            startedAtMs = 10_000L,
            anchors = emptyList(),
            totalSamples = 32_000uL,
        )
        val coord = DiarizationCoordinator(
            settingsProvider = { currentSettings },
            hasModels = { modelsPresent },
            runner = { _, _, s ->
                runnerCalls++
                lastEnabledSeen = s?.diarizationEnabled
                DiarizeWavResult.Turns(listOf(SpeakerTurn(0L, 2_000L, 5L)))
            },
            loadConversation = { fakeConv },
            loadRetainedAudio = { fakeInfo },
            applyTurns = { _, turns ->
                appliedTurns = turns
                1
            },
        )

        // 1) 비활성/미설치 시 isReady=false 및 rediarizeAfterSession 즉시 조기 종료
        assertEquals(false, coord.isReady(SENSE_VOICE_MODEL_ID))
        assertEquals(RediarizeOutcome.Disabled, coord.rediarizeAfterSession("c1"))
        currentSettings = testSettings(enabled = true)
        assertEquals(false, coord.isReady(SENSE_VOICE_MODEL_ID))
        assertEquals(RediarizeOutcome.NotInstalled, coord.rediarizeAfterSession("c1"))
        assertEquals(0, runnerCalls)

        // 2) 모델 설치 + 활성화 시 isReady=true
        modelsPresent = true
        assertTrue(coord.isReady(SENSE_VOICE_MODEL_ID))

        // 3) 자동 구분이 꺼져 있어도 수동 실행(isManual=true)은 1회 오버라이드한다.
        currentSettings = testSettings(enabled = false)
        val manual = coord.rediarizeConversation("c1", isManual = true)
        assertEquals(RediarizeOutcome.Done(speakerCount = 1, changedSegments = 1), manual)
        assertEquals(true, lastEnabledSeen)
        assertEquals(listOf(0L), appliedTurns.map { it.speakerId })
    }

    @Test
    fun `SherpaDiarizer는 processLock으로 동시 네이티브 진입을 차단한다`() = runBlocking {
        val wav = File(root, "lock.wav").apply {
            val pcm = ByteArray(640)
            val bytes = ByteArray(44 + pcm.size)
            "RIFF".toByteArray().copyInto(bytes, 0)
            val riffSize = 36 + pcm.size
            bytes[4] = (riffSize and 0xFF).toByte()
            bytes[5] = ((riffSize ushr 8) and 0xFF).toByte()
            "WAVEfmt ".toByteArray().copyInto(bytes, 8)
            bytes[16] = 16
            bytes[20] = 1
            bytes[22] = 1
            bytes[24] = (16_000 and 0xFF).toByte()
            bytes[25] = ((16_000 ushr 8) and 0xFF).toByte()
            bytes[28] = (32_000 and 0xFF).toByte()
            bytes[29] = ((32_000 ushr 8) and 0xFF).toByte()
            bytes[32] = 2
            bytes[34] = 16
            "data".toByteArray().copyInto(bytes, 36)
            bytes[40] = (pcm.size and 0xFF).toByte()
            bytes[41] = ((pcm.size ushr 8) and 0xFF).toByte()
            writeBytes(bytes)
        }
        val entered = java.util.concurrent.CountDownLatch(1)
        val release = java.util.concurrent.CountDownLatch(1)
        val maxConcurrent = AtomicInteger(0)
        val current = AtomicInteger(0)
        val fakePaths = DiarizationModelPaths(
            segmentationFile = File(root, "seg2.onnx"),
            embeddingFile = File(root, "emb2.onnx"),
            embeddingKey = "campplus",
            memoryBytes = 1024L,
        )
        val diarizer = SherpaDiarizer(
            root = root,
            freeMemory = { Long.MAX_VALUE },
            scope = this,
            factory = DiarizationEngineFactory {
                object : DiarizationSession {
                    override fun process(samples: FloatArray): List<SpeakerTurn> {
                        val c = current.incrementAndGet()
                        maxConcurrent.updateAndGet { prev -> maxOf(prev, c) }
                        entered.countDown()
                        release.await()
                        current.decrementAndGet()
                        return listOf(SpeakerTurn(startMs = 0, endMs = 10, speakerId = 3))
                    }
                    override fun close() = Unit
                }
            },
            pathsResolver = { _, _ -> fakePaths },
        )

        val holder = Thread {
            val res = diarizer.diarizeWavTurns(wav, SENSE_VOICE_MODEL_ID, testSettings())
            assertTrue(res is DiarizeWavResult.Turns)
        }
        holder.start()
        assertTrue(entered.await(5, java.util.concurrent.TimeUnit.SECONDS))
        try {
            assertEquals(DiarizeWavResult.Busy, diarizer.diarizeWavTurns(wav, SENSE_VOICE_MODEL_ID, testSettings()))
            val liveSegs = listOf(segment("라이브", start = 0.0, end = 1.0, speakerId = 0))
            assertEquals(liveSegs, diarizer.diarize(FloatArray(320), liveSegs, SENSE_VOICE_MODEL_ID, testSettings()))
        } finally {
            release.countDown()
            holder.join(5_000)
        }
        assertEquals(1, maxConcurrent.get())
    }
}
