package org.libreomi.app.inference

import com.k2fsa.sherpa.onnx.FastClusteringConfig
import com.k2fsa.sherpa.onnx.OfflineSpeakerDiarization
import com.k2fsa.sherpa.onnx.OfflineSpeakerDiarizationConfig
import com.k2fsa.sherpa.onnx.OfflineSpeakerDiarizationSegment
import com.k2fsa.sherpa.onnx.OfflineSpeakerSegmentationModelConfig
import com.k2fsa.sherpa.onnx.OfflineSpeakerSegmentationPyannoteModelConfig
import com.k2fsa.sherpa.onnx.SpeakerEmbeddingExtractorConfig
import java.io.File
import kotlin.math.roundToLong
import kotlinx.coroutines.CoroutineScope
import uniffi.weft.InferenceFailure
import uniffi.weft.Segment
import uniffi.weft.Settings
import uniffi.weft.SpeakerTurn
import uniffi.weft.mapSpeakersByOverlap
import uniffi.weft.mapSpeakersByRelativeOverlap
import uniffi.weft.normalizeDiarizationEmbedding
import uniffi.weft.shouldRunOnDeviceDiarization

internal const val DEFAULT_DIARIZATION_THREADS = 2
internal const val DIARIZATION_IDLE_MS = 60_000L
internal const val DEFAULT_MIN_DURATION_ON = 0.25f
internal const val DEFAULT_MIN_DURATION_OFF = 0.2f
internal const val DEFAULT_WINDOW_SHIFT_RATIO = 0.1f

/** 설치 확인된 공용 화자 구분 모델 파일 경로(`pyannote-segmentation-3.0` + 임베딩). */
internal data class DiarizationModelPaths(
    val segmentationFile: File,
    val embeddingFile: File,
    val embeddingKey: String,
    val memoryBytes: Long,
)

/** 유휴 풀 캐시 키. 임베딩·임계값·최대 화자 수·스레드가 바뀌면 기존 인스턴스를 즉시 내린다. */
internal data class DiarizationPoolKey(
    val segmentationPath: String,
    val embeddingPath: String,
    val embeddingKey: String,
    val threshold: Float,
    val maxSpeakers: Int,
    val threads: Int,
)

internal interface DiarizationSession : AutoCloseable {
    /** 16 kHz 모노 float 오디오를 화자 발화 구간(0 ms 기준 상대 시각) 목록으로 반환한다. */
    fun process(samples: FloatArray): List<SpeakerTurn>
}

internal fun interface DiarizationEngineFactory {
    fun open(config: OfflineSpeakerDiarizationConfig): DiarizationSession
}

/**
 * 로컬 저장소에서 공용 화자 구분 모델(`pyannote-segmentation-3.0` + `campplus`/`titanet`)을 찾는다.
 * 미설치·손상 시 외부 네트워크 요청 없이 `null`을 돌려준다.
 */
internal fun resolveDiarizationModelPaths(
    root: File,
    rawEmbeddingModel: String,
): DiarizationModelPaths? {
    val embeddingKey = normalizeDiarizationEmbedding(rawEmbeddingModel)
    val segModel = DIARIZATION_CATALOG.first { it.id == DIARIZATION_PYANNOTE_ID }
    val embModel = DIARIZATION_CATALOG.first { it.id == diarizationEmbeddingModelId(embeddingKey) }
    val segDir = segModel.installedIn(root) ?: return null
    val embDir = embModel.installedIn(root) ?: return null
    if (!fragileFilesIntact(segDir, segModel)) return null
    val segFile = segDir.resolve(segModel.installs.keys.single())
    val embFile = embDir.resolve(embModel.installs.keys.single())
    return DiarizationModelPaths(
        segmentationFile = segFile,
        embeddingFile = embFile,
        embeddingKey = embeddingKey,
        memoryBytes = segModel.memoryBytes + embModel.memoryBytes,
    )
}

/** `Settings`의 화자 구분 옵션을 `sherpa-onnx 2.0.4` 설정으로 변환한다. */
internal fun buildDiarizationConfig(
    paths: DiarizationModelPaths,
    settings: Settings,
): OfflineSpeakerDiarizationConfig {
    val threads = resolveInferenceThreads(settings.diarizationThreads, DEFAULT_DIARIZATION_THREADS)
    val threshold = if (settings.diarizationThreshold.isFinite()) {
        settings.diarizationThreshold.coerceIn(0.1f, 1.5f)
    } else {
        0.5f
    }
    val maxSpeakers = settings.diarizationMaxSpeakers.toInt().coerceIn(0, 20)
    // FastClusteringConfig: numClusters <= 0 이면 threshold 기반 자동 추정(-1).
    val numClusters = if (maxSpeakers > 0) maxSpeakers else -1
    return OfflineSpeakerDiarizationConfig(
        segmentation = OfflineSpeakerSegmentationModelConfig(
            pyannote = OfflineSpeakerSegmentationPyannoteModelConfig(
                model = paths.segmentationFile.path,
                windowShiftRatio = DEFAULT_WINDOW_SHIFT_RATIO,
            ),
            numThreads = threads,
        ),
        embedding = SpeakerEmbeddingExtractorConfig(
            model = paths.embeddingFile.path,
            numThreads = threads,
        ),
        clustering = FastClusteringConfig(
            numClusters = numClusters,
            threshold = threshold,
        ),
        minDurationOn = DEFAULT_MIN_DURATION_ON,
        minDurationOff = DEFAULT_MIN_DURATION_OFF,
    )
}

internal fun diarizationPoolKey(
    paths: DiarizationModelPaths,
    config: OfflineSpeakerDiarizationConfig,
): DiarizationPoolKey = DiarizationPoolKey(
    segmentationPath = paths.segmentationFile.path,
    embeddingPath = paths.embeddingFile.path,
    embeddingKey = paths.embeddingKey,
    threshold = config.clustering.threshold,
    maxSpeakers = config.clustering.numClusters,
    threads = config.segmentation.numThreads,
)

/** 코어 FFI 정책으로 현재 설정·STT 모델에서 공용 화자 구분을 실행할지 판정한다. */
internal fun shouldDiarizeOnDevice(settings: Settings?, modelId: String): Boolean =
    settings != null && shouldRunOnDeviceDiarization(settings, modelId)

/** 네이티브 화자 구분 세그먼트를 코어 FFI `SpeakerTurn` 목록(밀리초)으로 변환한다. */
internal fun toSpeakerTurns(
    raw: Array<OfflineSpeakerDiarizationSegment>,
): List<SpeakerTurn> = raw.map { seg ->
    SpeakerTurn(
        startMs = (seg.start.toDouble() * 1_000.0).roundToLong(),
        endMs = (seg.end.toDouble() * 1_000.0).roundToLong(),
        speakerId = seg.speaker.toLong(),
    )
}

/**
 * 겹침 매핑 수학을 Kotlin에 중복 구현하지 않고 코어 FFI(`mapSpeakersByOverlap` /
 * `mapSpeakersByRelativeOverlap`)에 위임해 `speakerId`를 부여한다.
 */
internal fun mapSpeakersWithCoreFfi(
    segments: List<Segment>,
    turns: List<SpeakerTurn>,
    startedAtMs: Long? = null,
): List<Segment> {
    if (segments.isEmpty() || turns.isEmpty()) return segments
    val shiftedTurns = if (startedAtMs != null) {
        turns.map { turn ->
            turn.copy(
                startMs = turn.startMs + startedAtMs,
                endMs = turn.endMs + startedAtMs,
            )
        }
    } else {
        turns
    }
    val hasAbs = segments.all { it.startAt != null && it.endAt != null }
    if (hasAbs) return mapSpeakersByOverlap(segments, shiftedTurns)
    val hasNoneAbs = segments.none { it.startAt != null && it.endAt != null }
    if (hasNoneAbs) return mapSpeakersByRelativeOverlap(segments, turns)
    // 절대 시각이 섞여 있으면 원래 순서를 보존하면서 각 경로에 맞는 코어 FFI를 호출한다.
    val absIndexed = segments.withIndex().filter { it.value.startAt != null && it.value.endAt != null }
    val relIndexed = segments.withIndex().filter { it.value.startAt == null || it.value.endAt == null }
    val out = ArrayList<Segment>(segments)
    val mappedAbs = mapSpeakersByOverlap(absIndexed.map { it.value }, shiftedTurns)
    absIndexed.zip(mappedAbs).forEach { (orig, mapped) -> out[orig.index] = mapped }
    val mappedRel = mapSpeakersByRelativeOverlap(relIndexed.map { it.value }, turns)
    relIndexed.zip(mappedRel).forEach { (orig, mapped) -> out[orig.index] = mapped }
    return out
}

internal fun sherpaDiarizationFactory(): DiarizationEngineFactory = DiarizationEngineFactory { config ->
    val native = OfflineSpeakerDiarization(assetManager = null, config = config)
    object : DiarizationSession {
        override fun process(samples: FloatArray): List<SpeakerTurn> = toSpeakerTurns(native.process(samples))
        override fun close() = native.release()
    }
}

/**
 * `sherpa-onnx 2.0.4` 내장 `OfflineSpeakerDiarization`(`pyannote-segmentation-3.0` + `CAM++`/`TitaNet`)
 * 공용 화자 구분기. 60초 유휴 해제 풀을 사용하며 외부 네트워크 요청을 전혀 하지 않는다.
 */
internal class SherpaDiarizer(
    private val root: File,
    private val freeMemory: () -> Long,
    scope: CoroutineScope,
    private val factory: DiarizationEngineFactory = sherpaDiarizationFactory(),
    idleMs: Long = DIARIZATION_IDLE_MS,
    private val pathsResolver: (File, String) -> DiarizationModelPaths? = ::resolveDiarizationModelPaths,
) {
    private val pool = KeyedIdlePool<DiarizationPoolKey, DiarizationSession>(
        scope = scope,
        idleMs = idleMs,
        close = DiarizationSession::close,
    )

    /**
     * 모델이 설치돼 있고 코어 정책상 실행 대상이면 화자 ID가 매핑된 `segments`를 반환한다.
     * - 정책상 비활성/미설치/빈 입력: 오류 없이 원본 `segments`를 그대로 반환한다.
     * - 메모리 부족 또는 `OutOfMemoryError`: 풀을 비우고 `InferenceFailure.Retryable`로 변환한다.
     */
    fun diarize(
        audio: FloatArray,
        segments: List<Segment>,
        modelId: String,
        settings: Settings?,
        startedAtMs: Long? = null,
    ): List<Segment> {
        if (!shouldDiarizeOnDevice(settings, modelId) || audio.isEmpty() || segments.isEmpty()) {
            return segments
        }
        val activeSettings = settings ?: return segments
        val paths = pathsResolver(root, activeSettings.diarizationEmbeddingModel) ?: return segments
        val config = buildDiarizationConfig(paths, activeSettings)
        val key = diarizationPoolKey(paths, config)
        return try {
            val lease = pool.acquire(key) {
                if (freeMemory() < paths.memoryBytes) {
                    throw InferenceFailure.Retryable("diarization: not enough memory")
                }
                factory.open(config)
            }
            val turns = lease.use { it.value.process(audio) }
            mapSpeakersWithCoreFfi(segments, turns, startedAtMs)
        } catch (e: InferenceFailure) {
            throw e
        } catch (_: OutOfMemoryError) {
            pool.clear()
            throw InferenceFailure.Retryable("diarization: out of memory")
        } catch (e: Exception) {
            if ("alloc" in e.message.orEmpty()) {
                pool.clear()
                throw InferenceFailure.Retryable("diarization: out of memory")
            }
            throw InferenceFailure.Retryable("diarization: failed (${e.javaClass.simpleName})")
        } catch (e: LinkageError) {
            pool.clear()
            throw InferenceFailure.Permanent("diarization: ${e.javaClass.simpleName}")
        }
    }

    /** 유휴 상태인 화자 구분기를 즉시 해제한다. */
    fun clear() = pool.clear()
}
