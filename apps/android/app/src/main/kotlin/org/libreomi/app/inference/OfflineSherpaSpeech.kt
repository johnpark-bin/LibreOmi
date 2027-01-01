package org.libreomi.app.inference

import com.k2fsa.sherpa.onnx.OfflineCohereTranscribeModelConfig
import com.k2fsa.sherpa.onnx.OfflineModelConfig
import com.k2fsa.sherpa.onnx.OfflineRecognizer
import com.k2fsa.sherpa.onnx.OfflineRecognizerConfig
import com.k2fsa.sherpa.onnx.OfflineSenseVoiceModelConfig
import com.k2fsa.sherpa.onnx.SileroVadModelConfig
import com.k2fsa.sherpa.onnx.Vad
import com.k2fsa.sherpa.onnx.VadModelConfig
import java.io.File
import java.util.Locale

/** 발열 및 온디바이스 LLM 메모리·CPU 경합을 줄이기 위한 오프라인 전사 스레드 수. */
internal const val OFFLINE_NUM_THREADS = 2

/** Cohere Transcribe 2.0 Nano가 지원하는 14개 ISO-639-1 언어 코드. */
internal val COHERE_SUPPORTED_LANGUAGES: Set<String> = setOf(
    "ar", "de", "el", "en", "es", "fr", "it", "ja", "ko", "nl", "pl", "pt", "vi", "zh",
)

/** SenseVoice Small이 직접 지정으로 지원하는 언어 코드(그 외·빈 값은 `"auto"`). */
internal val SENSE_VOICE_SUPPORTED_LANGUAGES: Set<String> = setOf(
    "auto", "zh", "en", "ja", "ko", "yue",
)

/**
 * `OfflineCohereTranscribeModelConfig`는 명시 언어를 권장한다(OMA-4).
 * `speechLanguage`가 비어 있거나 미지원(`auto` 포함)이면 기기 언어, 기기 언어도 미지원이면 `"en"`으로 폴백한다.
 */
internal fun resolveCohereLanguage(
    speechLanguage: String,
    deviceLang: String = Locale.getDefault().language,
): String {
    val explicit = normalizeSpeechLanguage(speechLanguage)
    if (explicit in COHERE_SUPPORTED_LANGUAGES) return explicit
    val device = normalizeSpeechLanguage(deviceLang)
    if (device in COHERE_SUPPORTED_LANGUAGES) return device
    return "en"
}

/** `OfflineSenseVoiceModelConfig`용 언어 코드(OMA-5). 비어 있거나 미지원이면 `"auto"`를 쓴다. */
internal fun resolveSenseVoiceLanguage(speechLanguage: String): String {
    val normalized = normalizeSpeechLanguage(speechLanguage)
    return if (normalized in SENSE_VOICE_SUPPORTED_LANGUAGES) normalized else "auto"
}

internal enum class SpeechBackendKind {
    ONLINE_STREAMING,
    OFFLINE_UTTERANCE,
}

internal fun speechBackendKindFor(model: CatalogModel): SpeechBackendKind = when (model.sttEngine) {
    SttEngine.ONLINE_NEMOTRON -> SpeechBackendKind.ONLINE_STREAMING
    SttEngine.OFFLINE_COHERE, SttEngine.OFFLINE_SENSE_VOICE -> SpeechBackendKind.OFFLINE_UTTERANCE
}

/**
 * 인식기 유휴 풀의 캐시 키.
 * - `ONLINE_NEMOTRON`: 언어를 스트림마다 지정하므로 언어 변경으로 재적재하지 않는다.
 * - `OFFLINE_COHERE` / `OFFLINE_SENSE_VOICE`: 모델 설정에 언어가 들어가므로 해석된 언어별로 구분한다.
 */
internal data class SttPoolKey(
    val modelId: String,
    val engine: SttEngine,
    val language: String,
)

internal fun sttPoolKey(
    model: CatalogModel,
    language: String,
    deviceLang: String = Locale.getDefault().language,
): SttPoolKey {
    val resolvedLang = when (model.sttEngine) {
        SttEngine.ONLINE_NEMOTRON -> ""
        SttEngine.OFFLINE_COHERE -> resolveCohereLanguage(language, deviceLang)
        SttEngine.OFFLINE_SENSE_VOICE -> resolveSenseVoiceLanguage(language)
    }
    return SttPoolKey(model.id, model.sttEngine, resolvedLang)
}

internal fun offlineRecognizerConfig(
    model: CatalogModel,
    dir: File,
    language: String,
): OfflineRecognizerConfig {
    val modelConfig = when (model.sttEngine) {
        SttEngine.OFFLINE_COHERE -> OfflineModelConfig(
            cohereTranscribe = OfflineCohereTranscribeModelConfig(
                encoder = dir.resolve("encoder.onnx").path,
                decoder = dir.resolve("decoder.onnx").path,
                language = language,
                usePunct = true,
                useItn = true,
            ),
            tokens = dir.resolve("tokens.txt").path,
            numThreads = OFFLINE_NUM_THREADS,
        )
        SttEngine.OFFLINE_SENSE_VOICE -> OfflineModelConfig(
            senseVoice = OfflineSenseVoiceModelConfig(
                model = dir.resolve("model.int8.onnx").path,
                language = language,
                useInverseTextNormalization = true,
            ),
            tokens = dir.resolve("tokens.txt").path,
            numThreads = OFFLINE_NUM_THREADS,
        )
        SttEngine.ONLINE_NEMOTRON -> error("ONLINE_NEMOTRON does not use OfflineRecognizer")
    }
    return OfflineRecognizerConfig(modelConfig = modelConfig)
}

internal fun openOfflineRecognizer(
    model: CatalogModel,
    dir: File,
    language: String,
): OfflineRecognizer = OfflineRecognizer(
    assetManager = null,
    config = offlineRecognizerConfig(model, dir, language),
)

/**
 * 진행 중인 단일 발화의 오디오를 상한(`maxSamples`) 내에서 모은다.
 * 기본 상한은 preroll(약 1초) + 최대 발화(30초) + 끝 반올림을 여유 있게 수용하는 32초(약 2 MB)다.
 */
internal class UtteranceBuffer(
    private val maxSamples: Int = MAX_BUFFER_SAMPLES,
) {
    private val chunks = ArrayList<FloatArray>()
    var size: Int = 0
        private set

    fun append(samples: FloatArray) {
        if (samples.isEmpty()) return
        val remaining = maxSamples - size
        if (remaining <= 0) return
        val slice = if (samples.size <= remaining) samples.copyOf() else samples.copyOf(remaining)
        chunks += slice
        size += slice.size
    }

    fun drain(): FloatArray {
        if (size == 0) return FloatArray(0)
        val out = FloatArray(size)
        var offset = 0
        for (chunk in chunks) {
            chunk.copyInto(out, offset)
            offset += chunk.size
        }
        clear()
        return out
    }

    fun clear() {
        chunks.clear()
        size = 0
    }

    companion object {
        const val MAX_BUFFER_SAMPLES = 32 * SpeechStream.RATE
    }
}

/**
 * 네이티브 JNI 없이도 발화 버퍼링·상한 보호·디코드 결과 반환·종료 시 정리를 검증할 수 있는
 * 오프라인 발화 단위 `SpeechEngine` 코어.
 */
internal class OfflineSpeechCore(
    private val detectSpeech: (FloatArray) -> Boolean,
    private val decodeAudio: (FloatArray) -> String,
    private val resetVad: () -> Unit,
    private val releaseResources: () -> Unit,
    maxBufferSamples: Int = UtteranceBuffer.MAX_BUFFER_SAMPLES,
) : SpeechEngine {
    internal val buffer = UtteranceBuffer(maxBufferSamples)

    override fun isSpeech(window: FloatArray): Boolean = detectSpeech(window)

    override fun accept(samples: FloatArray): String {
        buffer.append(samples)
        // 오프라인 모델은 발화 중간 자막을 내지 않는다.
        return ""
    }

    override fun endUtterance(): String {
        val audio = buffer.drain()
        if (audio.isEmpty()) return ""
        return decodeAudio(audio)
    }

    override fun resetSpeech() {
        buffer.clear()
        resetVad()
    }

    override fun close() {
        buffer.clear()
        releaseResources()
    }
}

/**
 * `OfflineRecognizer` + `Silero VAD` 발화 단위 전사 엔진.
 * `recognizer`는 빌려 쓰며 닫을 때 버퍼와 `vad`를 즉시 해제하고 `release`로 풀에 돌려준다.
 */
internal class OfflineSherpaSpeech(
    private val recognizer: OfflineRecognizer,
    dir: File,
    private val release: () -> Unit,
) : SpeechEngine {
    private val vad = Vad(
        config = VadModelConfig(
            sileroVadModelConfig = SileroVadModelConfig(
                model = dir.resolve("silero_vad.onnx").path,
                threshold = 0.5f,
                minSilenceDuration = SpeechStream.MIN_SILENCE.toFloat() / SpeechStream.RATE,
                minSpeechDuration = SpeechStream.MIN_SPEECH.toFloat() / SpeechStream.RATE,
                windowSize = SpeechStream.WINDOW,
                maxSpeechDuration = MAX_VAD_SPEECH_SECONDS,
            ),
            sampleRate = SpeechStream.RATE,
        ),
    )

    private val core = OfflineSpeechCore(
        detectSpeech = { window ->
            vad.acceptWaveform(window)
            // 발화 경계 판정만 쓰고 오디오는 UtteranceBuffer가 상한과 함께 관리한다.
            vad.clear()
            vad.isSpeechDetected()
        },
        decodeAudio = { audio -> decodeOfflineUtterance(recognizer, audio) },
        resetVad = vad::reset,
        releaseResources = {
            try {
                vad.release()
            } finally {
                release()
            }
        },
    )

    override fun isSpeech(window: FloatArray): Boolean = core.isSpeech(window)
    override fun accept(samples: FloatArray): String = core.accept(samples)
    override fun endUtterance(): String = core.endUtterance()
    override fun resetSpeech() = core.resetSpeech()
    override fun close() = core.close()

    private companion object {
        const val MAX_VAD_SPEECH_SECONDS = 25f

        fun decodeOfflineUtterance(recognizer: OfflineRecognizer, audio: FloatArray): String {
            val stream = recognizer.createStream()
            return try {
                stream.acceptWaveform(audio, SpeechStream.RATE)
                recognizer.decode(stream)
                recognizer.getResult(stream).text
            } finally {
                stream.release()
            }
        }
    }
}
