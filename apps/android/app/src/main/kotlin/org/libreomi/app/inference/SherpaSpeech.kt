package org.libreomi.app.inference

import com.k2fsa.sherpa.onnx.OnlineModelConfig
import com.k2fsa.sherpa.onnx.OnlineRecognizer
import com.k2fsa.sherpa.onnx.OnlineRecognizerConfig
import com.k2fsa.sherpa.onnx.OnlineStream
import com.k2fsa.sherpa.onnx.OnlineTransducerModelConfig
import com.k2fsa.sherpa.onnx.SileroVadModelConfig
import com.k2fsa.sherpa.onnx.Vad
import com.k2fsa.sherpa.onnx.VadModelConfig
import java.io.File
import java.security.MessageDigest

/** 깨졌을 때 sherpa-onnx가 예외 대신 프로세스를 끝내는 파일. 작아서 열 때마다 확인한다. */
private val FRAGILE = mapOf(
    "silero_vad.onnx" to VAD.sha256,
    "tokens.txt" to "729cc103155bafa785f9cd45746cd41cabe97eab7182fc04d594129587958f8a",
)

internal fun fragileFilesIntact(dir: File) = FRAGILE.all { (name, sha256) ->
    MessageDigest.getInstance("SHA-256").digest(dir.resolve(name).readBytes()).toHex() == sha256
}

internal fun openRecognizer(dir: File) = OnlineRecognizer(
    config = OnlineRecognizerConfig(
        modelConfig = OnlineModelConfig(
            transducer = OnlineTransducerModelConfig(
                encoder = dir.resolve("encoder.int8.onnx").path,
                decoder = dir.resolve("decoder.int8.onnx").path,
                joiner = dir.resolve("joiner.int8.onnx").path,
            ),
            tokens = dir.resolve("tokens.txt").path,
            numThreads = 2,
        ),
        // 발화는 VAD로 나눈다.
        enableEndpoint = false,
    ),
)

/** `recognizer`는 빌려 쓴다. 닫을 때 `release`로 돌려준다. */
internal class SherpaSpeech(
    private val recognizer: OnlineRecognizer,
    dir: File,
    /** 비어 있으면 모델이 언어를 알아낸다. */
    private val language: String,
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
                maxSpeechDuration = 20f,
            ),
            sampleRate = SpeechStream.RATE,
        ),
    )
    private var stream: OnlineStream? = null

    override fun isSpeech(window: FloatArray): Boolean {
        vad.acceptWaveform(window)
        // 발화의 경계만 쓴다. VAD가 모아 둔 오디오는 버린다.
        vad.clear()
        return vad.isSpeechDetected()
    }

    override fun accept(samples: FloatArray): String {
        val stream = stream ?: recognizer.createStream().also {
            it.setOption("language", language.ifEmpty { "auto" })
            stream = it
        }
        stream.acceptWaveform(samples, SpeechStream.RATE)
        return decode(stream)
    }

    override fun endUtterance(): String {
        val stream = stream ?: return ""
        // 모델은 앞을 조금 더 들어야 마지막 말을 낸다.
        stream.acceptWaveform(FloatArray(TAIL_PADDING), SpeechStream.RATE)
        stream.inputFinished()
        return decode(stream).also { dropStream() }
    }

    override fun resetSpeech() = vad.reset()

    override fun close() {
        dropStream()
        vad.release()
        release()
    }

    private fun dropStream() {
        stream?.release()
        stream = null
    }

    private fun decode(stream: OnlineStream): String {
        while (recognizer.isReady(stream)) recognizer.decode(stream)
        return recognizer.getResult(stream).text
    }

    private companion object {
        const val TAIL_PADDING = SpeechStream.RATE * 8 / 10
    }
}
