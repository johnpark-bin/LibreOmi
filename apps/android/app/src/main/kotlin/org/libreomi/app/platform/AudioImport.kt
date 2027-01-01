package org.libreomi.app.platform

import android.content.Context
import android.media.AudioFormat
import android.media.MediaCodec
import android.media.MediaExtractor
import android.media.MediaFormat
import android.net.Uri
import android.util.Log
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.Composable
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.viewModelScope
import java.io.BufferedOutputStream
import java.io.File
import java.io.FileOutputStream
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.libreomi.app.R
import org.libreomi.app.ui.LocalUi
import org.libreomi.app.ui.Routes
import org.libreomi.app.ui.problem
import org.libreomi.app.ui.text
import org.libreomi.app.ui.toText
import uniffi.weft.CoreException
import uniffi.weft.State

const val AUDIO_IMPORT_SAMPLE_RATE = 16_000
private const val WAV_HEADER_SIZE = 44
private const val MAX_WAV_DATA_BYTES = Int.MAX_VALUE.toLong() - 36L
private const val CODEC_TIMEOUT_US = 10_000L
private const val MAX_IDLE_POLLS = 500

val AUDIO_IMPORT_EXTENSIONS = setOf("wav", "m4a", "mp3", "aac", "flac", "ogg", "opus")
val AUDIO_IMPORT_MIME_TYPES = arrayOf("audio/*")

/** SAF 디코딩용 샘플 인코딩 표현(순수 JVM 단위 테스트 분리). */
enum class PcmEncoding(val bytesPerSample: Int) {
    PCM_16(2),
    PCM_8(1),
    PCM_FLOAT(4),
}

fun pcmEncodingFromAndroid(encoding: Int): PcmEncoding? = when (encoding) {
    AudioFormat.ENCODING_PCM_16BIT -> PcmEncoding.PCM_16
    AudioFormat.ENCODING_PCM_8BIT -> PcmEncoding.PCM_8
    AudioFormat.ENCODING_PCM_FLOAT -> PcmEncoding.PCM_FLOAT
    else -> null
}

/** MIME 타입이 외부 오디오 가져오기 대상인지 판별한다(비디오·이미지·텍스트는 명시 거부). */
fun isSupportedAudioMime(mime: String?): Boolean {
    val clean = mime?.trim()?.lowercase().orEmpty()
    if (clean.isEmpty()) return true
    if (clean.startsWith("audio/")) return true
    return clean == "application/ogg" || clean == "application/octet-stream"
}

/** 확장자(소문자)가 지원 오디오 형식인지 판별한다. */
fun isSupportedAudioExtension(extension: String): Boolean =
    extension.trim().lowercase().removePrefix(".") in AUDIO_IMPORT_EXTENSIONS

/** 16 kHz 모노 PCM16 표준 RIFF/WAVE 헤더(44바이트, 리틀엔디언)를 만든다. */
fun buildPcm16WavHeader(
    dataLen: Int,
    sampleRate: Int = AUDIO_IMPORT_SAMPLE_RATE,
    channels: Int = 1,
): ByteArray {
    val safeData = dataLen.coerceAtLeast(0)
    val safeChannels = channels.coerceAtLeast(1)
    val byteRate = sampleRate * safeChannels * 2
    val blockAlign = safeChannels * 2
    val buffer = ByteBuffer.allocate(WAV_HEADER_SIZE).order(ByteOrder.LITTLE_ENDIAN)
    buffer.put('R'.code.toByte())
    buffer.put('I'.code.toByte())
    buffer.put('F'.code.toByte())
    buffer.put('F'.code.toByte())
    buffer.putInt(36 + safeData)
    buffer.put('W'.code.toByte())
    buffer.put('A'.code.toByte())
    buffer.put('V'.code.toByte())
    buffer.put('E'.code.toByte())
    buffer.put('f'.code.toByte())
    buffer.put('m'.code.toByte())
    buffer.put('t'.code.toByte())
    buffer.put(' '.code.toByte())
    buffer.putInt(16) // PCM fmt chunk size
    buffer.putShort(1) // PCM audio format
    buffer.putShort(safeChannels.toShort())
    buffer.putInt(sampleRate)
    buffer.putInt(byteRate)
    buffer.putShort(blockAlign.toShort())
    buffer.putShort(16) // bits per sample
    buffer.put('d'.code.toByte())
    buffer.put('a'.code.toByte())
    buffer.put('t'.code.toByte())
    buffer.put('a'.code.toByte())
    buffer.putInt(safeData)
    return buffer.array()
}

/**
 * 다채널 PCM 청크를 모노 16 kHz PCM16으로 스트리밍 변환한다.
 * 청크 경계에서도 직전 샘플과 위상(`position`)을 이어 받아 클릭 잡음을 피한다.
 */
class PcmResampler(
    sampleRate: Int,
    channels: Int,
    private val encoding: PcmEncoding = PcmEncoding.PCM_16,
    private val targetSampleRate: Int = AUDIO_IMPORT_SAMPLE_RATE,
) {
    private val srcRate = sampleRate.coerceAtLeast(1)
    private val srcChannels = channels.coerceAtLeast(1)
    private val step = srcRate.toDouble() / targetSampleRate.toDouble()
    private var position = 0.0
    private var prevSample = 0f
    private var hasPrev = false
    private var frameOffset = 0L

    /** 입력 바이트 배열의 `[0, length)` 구간을 변환해 리틀엔디언 PCM16 바이트로 돌려준다. */
    fun process(bytes: ByteArray, length: Int = bytes.size): ByteArray {
        val safeLen = length.coerceIn(0, bytes.size)
        val frameBytes = encoding.bytesPerSample * srcChannels
        val frameCount = safeLen / frameBytes
        if (frameCount <= 0) return ByteArray(0)

        val mono = FloatArray(frameCount)
        var offset = 0
        for (i in 0 until frameCount) {
            var sum = 0f
            for (ch in 0 until srcChannels) {
                sum += readSample(bytes, offset, encoding)
                offset += encoding.bytesPerSample
            }
            mono[i] = sum / srcChannels.toFloat()
        }
        return resampleMono(mono)
    }

    private fun resampleMono(mono: FloatArray): ByteArray {
        if (mono.isEmpty()) return ByteArray(0)
        if (srcRate == targetSampleRate) {
            val out = ByteArray(mono.size * 2)
            for (i in mono.indices) {
                writePcm16(out, i * 2, mono[i])
            }
            prevSample = mono.last()
            hasPrev = true
            frameOffset += mono.size
            return out
        }
        val windowStart = frameOffset - if (hasPrev) 1L else 0L
        val windowEnd = frameOffset + mono.size - 1L
        val maxEstimate = ((mono.size / step).toInt() + 4).coerceAtLeast(4)
        val samples = ShortArray(maxEstimate)
        var count = 0

        fun sampleAt(globalIndex: Long): Float {
            if (hasPrev && globalIndex == frameOffset - 1L) return prevSample
            val local = (globalIndex - frameOffset).toInt().coerceIn(0, mono.lastIndex)
            return mono[local]
        }

        while (position <= windowEnd.toDouble()) {
            val idx0 = kotlin.math.floor(position).toLong().coerceIn(windowStart, windowEnd)
            val idx1 = (idx0 + 1L).coerceAtMost(windowEnd)
            val frac = (position - idx0.toDouble()).toFloat().coerceIn(0f, 1f)
            val s0 = sampleAt(idx0)
            val s1 = sampleAt(idx1)
            val interpolated = s0 + (s1 - s0) * frac
            if (count == samples.size) {
                break
            }
            samples[count++] = floatToPcm16(interpolated)
            position += step
        }

        prevSample = mono.last()
        hasPrev = true
        frameOffset += mono.size

        val out = ByteArray(count * 2)
        for (i in 0 until count) {
            val s = samples[i].toInt()
            out[i * 2] = (s and 0xFF).toByte()
            out[i * 2 + 1] = ((s ushr 8) and 0xFF).toByte()
        }
        return out
    }
}

private fun readSample(bytes: ByteArray, offset: Int, encoding: PcmEncoding): Float = when (encoding) {
    PcmEncoding.PCM_16 -> {
        val lo = bytes[offset].toInt() and 0xFF
        val hi = bytes[offset + 1].toInt() shl 8
        ((lo or hi).toShort().toFloat()) / 32768f
    }
    PcmEncoding.PCM_8 -> {
        val unsigned = bytes[offset].toInt() and 0xFF
        (unsigned - 128) / 128f
    }
    PcmEncoding.PCM_FLOAT -> {
        val bits = (bytes[offset].toInt() and 0xFF) or
            ((bytes[offset + 1].toInt() and 0xFF) shl 8) or
            ((bytes[offset + 2].toInt() and 0xFF) shl 16) or
            ((bytes[offset + 3].toInt() and 0xFF) shl 24)
        java.lang.Float.intBitsToFloat(bits).coerceIn(-1f, 1f)
    }
}

private fun floatToPcm16(sample: Float): Short {
    val clamped = sample.coerceIn(-1f, 1f)
    return (clamped * 32767f).toInt().coerceIn(Short.MIN_VALUE.toInt(), Short.MAX_VALUE.toInt()).toShort()
}

private fun writePcm16(out: ByteArray, offset: Int, sample: Float) {
    val v = floatToPcm16(sample).toInt()
    out[offset] = (v and 0xFF).toByte()
    out[offset + 1] = ((v ushr 8) and 0xFF).toByte()
}

/** 외부 오디오 디코딩 실패 사유. */
sealed class AudioImportFailure(val messageRes: Int, detail: String? = null) : Exception(detail) {
    data object UnsupportedFormat : AudioImportFailure(R.string.import_audio_error_unsupported)
    data object NoAudioTrack : AudioImportFailure(R.string.import_audio_error_no_track)
    data object EmptyAudio : AudioImportFailure(R.string.import_audio_error_empty)
    class DecodeFailed(detail: String? = null) : AudioImportFailure(R.string.import_audio_error_decode, detail)
}

data class ImportedAudio(
    val wavFile: File,
    val durationMs: Long,
    val sampleCount: Long,
)

/**
 * Android `MediaExtractor` + `MediaCodec`으로 외부 오디오 URI를 임시 16 kHz 모노 PCM16 WAV 파일로 디코딩한다.
 * 실패하거나 비디오 전용/지원 불가 코덱이면 임시 파일을 즉시 삭제하고 [AudioImportFailure]를 던진다.
 */
suspend fun decodeAudioUriToWav(
    context: Context,
    uri: Uri,
    cacheDir: File,
    onTempFileCreated: (File) -> Unit = {},
): ImportedAudio {
    val mimeHint = context.contentResolver.getType(uri)
    if (!isSupportedAudioMime(mimeHint)) {
        throw AudioImportFailure.UnsupportedFormat
    }
    cacheDir.mkdirs()
    val tmpFile = File.createTempFile("weft-import-", ".wav", cacheDir)
    onTempFileCreated(tmpFile)
    var extractor: MediaExtractor? = null
    var codec: MediaCodec? = null
    var completed = false
    try {
        extractor = MediaExtractor().apply {
            setDataSource(context, uri, null)
        }
        var audioTrack = -1
        var audioFormat: MediaFormat? = null
        var hasVideoTrack = false
        for (i in 0 until extractor.trackCount) {
            val format = extractor.getTrackFormat(i)
            val mime = format.getString(MediaFormat.KEY_MIME)?.lowercase().orEmpty()
            if (mime.startsWith("video/")) {
                hasVideoTrack = true
            } else if (mime.startsWith("audio/") && audioTrack < 0) {
                audioTrack = i
                audioFormat = format
            }
        }
        if (hasVideoTrack) {
            throw AudioImportFailure.UnsupportedFormat
        }
        val format = audioFormat ?: throw AudioImportFailure.NoAudioTrack
        val mime = format.getString(MediaFormat.KEY_MIME) ?: throw AudioImportFailure.UnsupportedFormat
        extractor.selectTrack(audioTrack)

        var sampleRate = format.safeInt(MediaFormat.KEY_SAMPLE_RATE, AUDIO_IMPORT_SAMPLE_RATE)
        var channels = format.safeInt(MediaFormat.KEY_CHANNEL_COUNT, 1)
        var encoding = pcmEncodingFromAndroid(format.safeInt(MediaFormat.KEY_PCM_ENCODING, AudioFormat.ENCODING_PCM_16BIT))
            ?: throw AudioImportFailure.UnsupportedFormat
        var resampler = PcmResampler(sampleRate, channels, encoding)

        codec = try {
            MediaCodec.createDecoderByType(mime).apply {
                configure(format, null, null, 0)
                start()
            }
        } catch (e: RuntimeException) {
            throw AudioImportFailure.UnsupportedFormat
        }

        val info = MediaCodec.BufferInfo()
        var inputDone = false
        var outputDone = false
        var idlePolls = 0
        var totalDataBytes = 0L
        var scratch = ByteArray(0)

        BufferedOutputStream(FileOutputStream(tmpFile)).use { out ->
            out.write(ByteArray(WAV_HEADER_SIZE))
            while (!outputDone) {
                currentCoroutineContext().ensureActive()
                var progressed = false
                if (!inputDone) {
                    val inputIndex = codec.dequeueInputBuffer(CODEC_TIMEOUT_US)
                    if (inputIndex >= 0) {
                        progressed = true
                        val inputBuffer = codec.getInputBuffer(inputIndex)
                        if (inputBuffer == null) {
                            codec.queueInputBuffer(inputIndex, 0, 0, 0, 0)
                        } else {
                            inputBuffer.clear()
                            val read = extractor.readSampleData(inputBuffer, 0)
                            if (read < 0) {
                                codec.queueInputBuffer(
                                    inputIndex, 0, 0, 0, MediaCodec.BUFFER_FLAG_END_OF_STREAM,
                                )
                                inputDone = true
                            } else {
                                codec.queueInputBuffer(inputIndex, 0, read, extractor.sampleTime, 0)
                                extractor.advance()
                            }
                        }
                    }
                }
                when (val outputIndex = codec.dequeueOutputBuffer(info, CODEC_TIMEOUT_US)) {
                    MediaCodec.INFO_TRY_AGAIN_LATER -> Unit
                    MediaCodec.INFO_OUTPUT_FORMAT_CHANGED -> {
                        progressed = true
                        val next = codec.outputFormat
                        sampleRate = next.safeInt(MediaFormat.KEY_SAMPLE_RATE, sampleRate)
                        channels = next.safeInt(MediaFormat.KEY_CHANNEL_COUNT, channels)
                        encoding = pcmEncodingFromAndroid(
                            next.safeInt(MediaFormat.KEY_PCM_ENCODING, AudioFormat.ENCODING_PCM_16BIT),
                        ) ?: throw AudioImportFailure.UnsupportedFormat
                        resampler = PcmResampler(sampleRate, channels, encoding)
                    }
                    else -> if (outputIndex >= 0) {
                        progressed = true
                        val buffer = codec.getOutputBuffer(outputIndex)
                        if (buffer != null && info.size > 0 && (info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG) == 0) {
                            buffer.position(info.offset)
                            buffer.limit(info.offset + info.size)
                            if (scratch.size < info.size) scratch = ByteArray(info.size)
                            buffer.get(scratch, 0, info.size)
                            val converted = resampler.process(scratch, info.size)
                            if (converted.isNotEmpty()) {
                                if (totalDataBytes + converted.size > MAX_WAV_DATA_BYTES) {
                                    throw AudioImportFailure.DecodeFailed("wav size limit exceeded")
                                }
                                out.write(converted)
                                totalDataBytes += converted.size
                            }
                        }
                        codec.releaseOutputBuffer(outputIndex, false)
                        if ((info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0) {
                            outputDone = true
                        }
                    }
                }
                if (progressed) {
                    idlePolls = 0
                } else {
                    idlePolls++
                    if (idlePolls > MAX_IDLE_POLLS) {
                        throw AudioImportFailure.DecodeFailed("decoder timed out")
                    }
                }
            }
            out.flush()
        }

        if (totalDataBytes < 2L) {
            throw AudioImportFailure.EmptyAudio
        }
        RandomAccessFile(tmpFile, "rw").use { raf ->
            raf.seek(0)
            raf.write(buildPcm16WavHeader(totalDataBytes.toInt()))
        }
        val sampleCount = totalDataBytes / 2L
        val durationMs = (sampleCount * 1_000L) / AUDIO_IMPORT_SAMPLE_RATE.toLong()
        completed = true
        return ImportedAudio(tmpFile, durationMs, sampleCount)
    } catch (e: CancellationException) {
        throw e
    } catch (e: AudioImportFailure) {
        throw e
    } catch (e: Exception) {
        Log.w(AndroidLog.TAG, "task=audio.import result=failed error=${e.javaClass.simpleName}")
        throw AudioImportFailure.DecodeFailed(e.javaClass.simpleName)
    } finally {
        try {
            codec?.stop()
        } catch (_: RuntimeException) {
            // 해제 전 정지 실패는 무시한다.
        }
        try {
            codec?.release()
        } catch (_: RuntimeException) {
            // 이미 해제된 경우 무시한다.
        }
        try {
            extractor?.release()
        } catch (_: RuntimeException) {
            // 이미 해제된 경우 무시한다.
        }
        if (!completed && tmpFile.exists()) {
            tmpFile.delete()
        }
    }
}

private fun MediaFormat.safeInt(key: String, fallback: Int): Int =
    if (containsKey(key)) getInteger(key) else fallback

/**
 * 오디오 디코딩과 대기열 등록을 실행하고, 성공·실패·코루틴 취소 어느 경로에서든 임시 WAV 파일을 정리한다.
 * 디코딩 직후 `CancellationException`으로 반환값이 유실되지 않도록 생성 시점에 파일 참조를 기록하고
 * `NonCancellable` 문맥에서 삭제한다.
 */
internal suspend fun runAudioImport(
    decode: suspend (onTempFileCreated: (File) -> Unit) -> ImportedAudio,
    enqueue: suspend (ImportedAudio) -> Unit,
    onDelete: (File) -> Boolean = { it.delete() },
): ImportedAudio {
    val created = AtomicReference<File?>(null)
    try {
        val imported = decode { file -> created.set(file) }
        created.set(imported.wavFile)
        enqueue(imported)
        return imported
    } finally {
        val file = created.getAndSet(null)
        if (file != null) {
            withContext(NonCancellable) {
                onDelete(file)
            }
        }
    }
}

/**
 * SAF 문서 선택기로 외부 오디오 파일을 골라 백그라운드에서 16 kHz 모노 PCM16 WAV로 디코딩한 뒤
 * 코어 전사 대기열(`importAudioWav`)에 투입한다. 임시 파일은 성공·실패·취소 모두 즉시 정리한다.
 */
@Composable
fun rememberAudioImporter(): () -> Unit {
    val ui = LocalUi.current
    val appContext = LocalContext.current.applicationContext
    val launcher = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        // 화면 전환으로 취소되지 않도록 Act의 ViewModel 스코프에서 실행하고,
        // 프로세스 종료·파괴로 취소돼도 runAudioImport의 NonCancellable 정리로 임시 파일을 지운다.
        ui.act.viewModelScope.launch {
            val activeState = ui.services.session.snapshot.value?.state
            if (activeState != null && activeState != State.IDLE) {
                ui.act.show(R.string.import_audio_busy)
                return@launch
            }
            ui.act.show(R.string.import_audio_started)
            try {
                runAudioImport(
                    decode = { onCreated ->
                        withContext(Dispatchers.IO) {
                            decodeAudioUriToWav(appContext, uri, appContext.cacheDir, onCreated)
                        }
                    },
                    enqueue = { imported ->
                        val wavPath = imported.wavFile.absolutePath
                        val startedAt = System.currentTimeMillis()
                        ui.data.io { importAudioWav(wavPath, startedAt) }
                    },
                )
                ui.act.show(text(R.string.import_audio_done), R.string.common_view) {
                    ui.go(Routes.QUEUE)
                }
            } catch (e: AudioImportFailure) {
                ui.act.show(e.messageRes)
            } catch (e: CoreException) {
                ui.act.show(e.problem().toText())
            }
        }
    }
    return { launcher.launch(AUDIO_IMPORT_MIME_TYPES) }
}
