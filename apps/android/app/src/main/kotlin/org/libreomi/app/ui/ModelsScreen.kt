package org.libreomi.app.ui

import android.content.res.Resources
import android.net.ConnectivityManager
import androidx.annotation.StringRes
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import org.libreomi.app.R
import org.libreomi.app.inference.COHERE_NANO_MODEL_ID
import org.libreomi.app.inference.DIARIZATION_CAMPPLUS_ID
import org.libreomi.app.inference.DIARIZATION_PYANNOTE_ID
import org.libreomi.app.inference.DIARIZATION_TITANET_ID
import org.libreomi.app.inference.GEMMA_4_E2B_GGUF_MODEL_ID
import org.libreomi.app.inference.HY_MT3_1_8B_GGUF_MODEL_ID
import org.libreomi.app.inference.ModelInfo
import org.libreomi.app.inference.ModelKind
import org.libreomi.app.inference.ModelState
import org.libreomi.app.inference.NEMOTRON_1120MS_MODEL_ID
import org.libreomi.app.inference.NEMOTRON_160MS_MODEL_ID
import org.libreomi.app.inference.NEMOTRON_320MS_MODEL_ID
import org.libreomi.app.inference.NEMOTRON_MODEL_ID
import org.libreomi.app.inference.QWEN3_ASR_06B_MODEL_ID
import org.libreomi.app.inference.QWEN_3_5_2B_GGUF_MODEL_ID
import org.libreomi.app.inference.QWEN_3_5_4B_GGUF_MODEL_ID
import org.libreomi.app.inference.SENSE_VOICE_MODEL_ID
import org.libreomi.app.inference.TINYASR_AUX_IDS
import org.libreomi.app.inference.TINYASR_LANGUAGE_PACK_IDS
import org.libreomi.app.inference.TINYASR_MODEL_ID
import org.libreomi.app.inference.TINYASR_PRIMARY_PACK_IDS
import org.libreomi.app.inference.TinyAsrStatus
import org.libreomi.app.inference.WHISPER_SMALL_MODEL_ID
import org.libreomi.app.inference.WHISPER_TURBO_MODEL_ID
import org.libreomi.app.inference.diarizationEmbeddingModelId
import org.libreomi.app.inference.isLlamaModelId
import org.libreomi.app.inference.isTinyAsrModelId
import org.libreomi.app.inference.llamaModelSpec
import org.libreomi.app.inference.nemotronModelIdForLatency
import org.libreomi.app.inference.requiredTinyAsrExtras
import org.libreomi.app.inference.tinyAsrPackLabel
import org.libreomi.app.inference.tinyAsrPackMatchesQuery
import org.libreomi.app.inference.tinyAsrStatus
import uniffi.weft.Settings
import uniffi.weft.normalizeDiarizationEmbedding

/** 모델 목록 상단 필터(전체 | 전사 | 추론 | 화자 구분). */
enum class ModelFilter(val routeArg: String, @param:StringRes val labelRes: Int) {
    ALL("all", R.string.models_filter_all),
    STT("stt", R.string.models_filter_stt),
    LLM("llm", R.string.models_filter_llm),
    DIARIZATION("diarization", R.string.models_filter_diarization),
    ;

    companion object {
        fun fromRouteArg(arg: String?): ModelFilter =
            entries.find { it.routeArg.equals(arg?.trim(), ignoreCase = true) } ?: ALL
    }
}

/** 상단 한 줄 요약에 들어갈 STT/LLM/공용 화자 구분 설치·권장 상태. */
data class ModelOverviewSummary(
    val sttName: String?,
    val sttReady: Boolean,
    val sttPackCount: Int,
    val llmName: String?,
    val llmReady: Boolean,
    val llmRecommended: Boolean,
    val diarizationEnabled: Boolean = false,
    val diarizationReady: Boolean = false,
    val diarizationEmbedding: String = "campplus",
)

private val NEMOTRON_VARIANT_IDS: Set<String> = setOf(
    NEMOTRON_160MS_MODEL_ID,
    NEMOTRON_320MS_MODEL_ID,
    NEMOTRON_MODEL_ID,
    NEMOTRON_1120MS_MODEL_ID,
)

internal fun isNemotronModelId(id: String): Boolean = id in NEMOTRON_VARIANT_IDS

/** 플랫폼 STT 모델 표시 순서(Cohere Nano → SenseVoice → Qwen3-ASR → Whisper → Nemotron). */
private fun sttDisplayRank(id: String): Int = when (id) {
    COHERE_NANO_MODEL_ID -> 0
    SENSE_VOICE_MODEL_ID -> 1
    QWEN3_ASR_06B_MODEL_ID -> 2
    WHISPER_SMALL_MODEL_ID -> 3
    WHISPER_TURBO_MODEL_ID -> 4
    NEMOTRON_160MS_MODEL_ID -> 5
    NEMOTRON_320MS_MODEL_ID -> 6
    NEMOTRON_1120MS_MODEL_ID -> 7
    NEMOTRON_MODEL_ID -> 8
    else -> 2
}

/** 추론·번역 LLM 모델 표시 순서(Gemma LiteRT → Gemma GGUF → Qwen3.5 2B/4B → Hy-MT3 1.8B). */
private fun llmDisplayRank(id: String): Int = when (id) {
    "gemma-4-e2b" -> 0
    "gemma-4-e4b" -> 1
    GEMMA_4_E2B_GGUF_MODEL_ID -> 2
    QWEN_3_5_2B_GGUF_MODEL_ID -> 3
    QWEN_3_5_4B_GGUF_MODEL_ID -> 4
    HY_MT3_1_8B_GGUF_MODEL_ID -> 5
    else -> 6
}

/** 공용 화자 구분 모델 표시 순서(pyannote 분할 → CAM++ 기본 → TitaNet 고정밀 대안). */
private fun diarizationDisplayRank(id: String): Int = when (id) {
    DIARIZATION_PYANNOTE_ID -> 0
    DIARIZATION_CAMPPLUS_ID -> 1
    DIARIZATION_TITANET_ID -> 2
    else -> 3
}

/**
 * UI 카드 표시 시 4개의 Nemotron 지연 변종을 현재 활성 지연(`latencyMs`) 카드 1장으로 묶는다.
 * 카탈로그 필터 함수(`filterPlatformModels`)는 전체 모델 목록을 그대로 유지한다.
 */
internal fun sttCardsForDisplay(
    sttModels: List<ModelInfo>,
    selectedSttId: String,
    nemotronLatencyMs: Int,
): List<ModelInfo> {
    val nemotrons = sttModels.filter { isNemotronModelId(it.id) }
    if (nemotrons.size <= 1) return sttModels
    val activeNemotronId = when {
        isNemotronModelId(selectedSttId) -> selectedSttId
        else -> nemotronModelIdForLatency(nemotronLatencyMs)
    }
    val chosenNemotron = nemotrons.find { it.id == activeNemotronId }
        ?: nemotrons.find { it.id == NEMOTRON_MODEL_ID }
        ?: nemotrons.first()
    var emittedNemotron = false
    return buildList {
        for (model in sttModels) {
            if (!isNemotronModelId(model.id)) {
                add(model)
            } else if (!emittedNemotron) {
                add(chosenNemotron)
                emittedNemotron = true
            }
        }
    }
}

/** TinyASR 언어팩 표시 순서: 활성(설치·진행 중) → 기본 4팩(`ko → en → ja → zh`) → 나머지 ID 순. */
internal fun sortTinyAsrLanguagePacks(
    packs: List<ModelInfo>,
    states: Map<String, ModelState>,
): List<ModelInfo> = packs.sortedWith(
    compareByDescending<ModelInfo> { isPackActive(states[it.id]) }
        .thenBy {
            val idx = TINYASR_PRIMARY_PACK_IDS.indexOf(it.id)
            if (idx >= 0) idx else TINYASR_PRIMARY_PACK_IDS.size
        }
        .thenBy { it.id },
)

/** TinyASR이 선택됐거나 언어팩이 1개 이상 설치돼 있으면 언어팩/보조 파일 영역을 기본 펼침 상태로 둔다. */
internal fun shouldExpandTinyAsrPacksByDefault(selectedSttId: String, readyPackCount: Int): Boolean =
    isTinyAsrModelId(selectedSttId) || readyPackCount > 0

/** 필터에 맞춰 플랫폼 모델 목록을 추리고 권장 모델을 먼저 배치한다. */
fun filterPlatformModels(models: List<ModelInfo>, filter: ModelFilter): List<ModelInfo> = when (filter) {
    ModelFilter.ALL -> models.sortedByDescending { it.recommended }
    ModelFilter.STT -> models.filter { it.kind == ModelKind.STT }.sortedWith(
        compareByDescending<ModelInfo> { it.recommended }.thenBy { sttDisplayRank(it.id) },
    )
    ModelFilter.LLM -> models.filter { it.kind == ModelKind.LLM }.sortedWith(
        compareByDescending<ModelInfo> { it.recommended }.thenBy { llmDisplayRank(it.id) },
    )
    ModelFilter.DIARIZATION -> models.filter { it.kind == ModelKind.DIARIZATION }.sortedWith(
        compareBy<ModelInfo> { diarizationDisplayRank(it.id) }.thenByDescending { it.recommended },
    )
}

/** 권장 요약 LLM(없으면 첫 LLM). `전체` 화면 상단 바로가기 카드에 쓴다. */
fun featuredLlmModel(models: List<ModelInfo>): ModelInfo? =
    models.chosen(ModelKind.LLM, "")

/** 현재 `onDeviceLlmModel` 설정이 가리키는 실효 LLM ID. */
fun effectiveOnDeviceLlmId(models: List<ModelInfo>, id: String): String =
    models.chosen(ModelKind.LLM, id)?.id ?: id

/** 공용 화자 구분(`pyannote` + 선택 임베딩)이 모두 설치 완료됐는지 확인한다. */
fun isDiarizationReady(embeddingModel: String, states: Map<String, ModelState>): Boolean =
    states[DIARIZATION_PYANNOTE_ID] == ModelState.Ready &&
        states[diarizationEmbeddingModelId(embeddingModel)] == ModelState.Ready

/** 모델 화면 상단 요약 데이터. 전사 기본 권장값은 `TinyASR`을 유지한다(OQ-8). */
fun buildModelOverviewSummary(
    models: List<ModelInfo>,
    states: Map<String, ModelState>,
    hasTinyAsr: Boolean,
    speechLanguage: String,
    selectedSttId: String,
    selectedLlmId: String,
    diarizationEnabled: Boolean = false,
    diarizationEmbedding: String = "campplus",
): ModelOverviewSummary {
    val tinyStatus = tinyAsrStatus(speechLanguage, states)
    val packCount = readyTinyAsrPackCount(states)
    val sttModel = models.find { it.kind == ModelKind.STT && it.id == selectedSttId }
    val (sttName, sttReady) = when {
        hasTinyAsr && isTinyAsrModelId(selectedSttId) -> "TinyASR" to (tinyStatus == TinyAsrStatus.READY)
        sttModel != null -> sttModel.name to (states[sttModel.id] == ModelState.Ready)
        hasTinyAsr -> "TinyASR" to (tinyStatus == TinyAsrStatus.READY)
        else -> null to false
    }
    val chosenLlm = models.chosen(ModelKind.LLM, selectedLlmId)
    val readyLlm = models.firstOrNull { it.kind == ModelKind.LLM && states[it.id] == ModelState.Ready }
    val llmTarget = when {
        chosenLlm != null && states[chosenLlm.id] == ModelState.Ready -> chosenLlm
        readyLlm != null -> readyLlm
        else -> chosenLlm
    }
    val normalizedEmb = normalizeDiarizationEmbedding(diarizationEmbedding)
    return ModelOverviewSummary(
        sttName = sttName,
        sttReady = sttReady,
        sttPackCount = if (hasTinyAsr && (isTinyAsrModelId(selectedSttId) || sttModel == null)) packCount else 0,
        llmName = llmTarget?.name,
        llmReady = llmTarget != null && states[llmTarget.id] == ModelState.Ready,
        llmRecommended = llmTarget?.recommended == true,
        diarizationEnabled = diarizationEnabled,
        diarizationReady = isDiarizationReady(normalizedEmb, states),
        diarizationEmbedding = normalizedEmb,
    )
}

// --- 모델 종속 하위 설정 업데이트 순수 함수(단위 테스트 대상) ----------------

internal fun updateTinyAsrLanguage(settings: Settings, language: String): Settings =
    settings.copy(
        speechLanguage = language,
        modelOptions = settings.modelOptions.copy(
            tinyasr = settings.modelOptions.tinyasr.copy(language = language),
        ),
    )

internal fun updateTinyAsrThreads(settings: Settings, threads: UByte): Settings {
    val clamped = threads.toInt().coerceIn(0, 8).toUByte()
    return settings.copy(
        tinyasrThreads = clamped,
        modelOptions = settings.modelOptions.copy(
            tinyasr = settings.modelOptions.tinyasr.copy(threads = clamped),
        ),
    )
}

internal fun updateCohereOptions(
    settings: Settings,
    language: String = settings.modelOptions.cohere.language,
    usePunct: Boolean = settings.modelOptions.cohere.usePunct,
    useItn: Boolean = settings.modelOptions.cohere.useItn,
    threads: UByte = settings.modelOptions.cohere.threads,
): Settings = settings.copy(
    modelOptions = settings.modelOptions.copy(
        cohere = settings.modelOptions.cohere.copy(
            language = language.trim(),
            usePunct = usePunct,
            useItn = useItn,
            threads = threads.toInt().coerceIn(0, 8).toUByte(),
        ),
    ),
)

internal fun updateSenseVoiceOptions(
    settings: Settings,
    language: String = settings.modelOptions.senseVoice.language,
    useItn: Boolean = settings.modelOptions.senseVoice.useItn,
    threads: UByte = settings.modelOptions.senseVoice.threads,
): Settings = settings.copy(
    modelOptions = settings.modelOptions.copy(
        senseVoice = settings.modelOptions.senseVoice.copy(
            language = language.trim(),
            useItn = useItn,
            threads = threads.toInt().coerceIn(0, 8).toUByte(),
        ),
    ),
)

internal fun updateWhisperOptions(
    settings: Settings,
    language: String = settings.modelOptions.whisper.language,
    threads: UByte = settings.modelOptions.whisper.threads,
): Settings = settings.copy(
    modelOptions = settings.modelOptions.copy(
        whisper = settings.modelOptions.whisper.copy(
            language = language.trim(),
            threads = threads.toInt().coerceIn(0, 8).toUByte(),
        ),
    ),
)

internal fun updateQwenAsrOptions(
    settings: Settings,
    language: String = settings.modelOptions.qwenAsr.language,
    chunkSeconds: UByte = settings.modelOptions.qwenAsr.chunkSeconds,
    threads: UByte = settings.modelOptions.qwenAsr.threads,
    hotwords: String = settings.modelOptions.qwenAsr.hotwords,
): Settings {
    val clampedChunk = chunkSeconds.toInt().let { if (it == 0) 25 else it.coerceIn(5, 30) }.toUByte()
    return settings.copy(
        modelOptions = settings.modelOptions.copy(
            qwenAsr = settings.modelOptions.qwenAsr.copy(
                language = language.trim(),
                chunkSeconds = clampedChunk,
                threads = threads.toInt().coerceIn(0, 8).toUByte(),
                hotwords = hotwords.trim(),
            ),
        ),
    )
}

internal fun updateNemotronOptions(
    settings: Settings,
    latencyMs: UShort = settings.modelOptions.nemotron.latencyMs,
    threads: UByte = settings.modelOptions.nemotron.threads,
): Settings {
    val normalizedLatency = when (latencyMs.toInt()) {
        160, 320, 560, 1120 -> latencyMs.toInt()
        else -> 560
    }
    val nextSttId = if (isNemotronModelId(settings.onDeviceSttModel)) {
        nemotronModelIdForLatency(normalizedLatency)
    } else {
        settings.onDeviceSttModel
    }
    return settings.copy(
        onDeviceSttModel = nextSttId,
        modelOptions = settings.modelOptions.copy(
            nemotron = settings.modelOptions.nemotron.copy(
                latencyMs = normalizedLatency.toUShort(),
                threads = threads.toInt().coerceIn(0, 8).toUByte(),
            ),
        ),
    )
}

internal fun updateLocalLlmOptions(
    settings: Settings,
    threads: UByte = settings.modelOptions.llm.threads,
    disableThinking: Boolean = settings.modelOptions.llm.disableThinking,
    useGpu: Boolean = settings.modelOptions.llm.useGpu,
    contextSize: UInt = settings.modelOptions.llm.contextSize,
): Settings {
    val clampedCtx = when {
        contextSize == 0u -> 4_096u
        contextSize < 1_024u -> 1_024u
        contextSize > 8_192u -> 8_192u
        else -> contextSize
    }
    return settings.copy(
        modelOptions = settings.modelOptions.copy(
            llm = settings.modelOptions.llm.copy(
                threads = threads.toInt().coerceIn(0, 8).toUByte(),
                disableThinking = disableThinking,
                useGpu = useGpu,
                contextSize = clampedCtx,
            ),
        ),
    )
}

internal fun updateDiarizationSettings(
    settings: Settings,
    enabled: Boolean = settings.diarizationEnabled,
    embeddingModel: String = settings.diarizationEmbeddingModel,
    threshold: Float = settings.diarizationThreshold,
    maxSpeakers: UByte = settings.diarizationMaxSpeakers,
    threads: UByte = settings.diarizationThreads,
): Settings = settings.copy(
    diarizationEnabled = enabled,
    diarizationEmbeddingModel = normalizeDiarizationEmbedding(embeddingModel),
    diarizationThreshold = if (threshold.isFinite()) threshold.coerceIn(0.1f, 1.5f) else 0.5f,
    diarizationMaxSpeakers = maxSpeakers.toInt().coerceIn(0, 20).toUByte(),
    diarizationThreads = threads.toInt().coerceIn(0, 8).toUByte(),
)

/** 1GB 이상이면 소수 1자리 GB, 미만이면 MB로 표시한다. */
fun Resources.memoryAmount(bytes: Long): String = if (bytes >= 1_000_000_000L) {
    getString(R.string.size_gb, bytes / 1_000_000_000.0)
} else {
    megabytes(bytes)
}

private val TINYASR_LANG_OPTIONS = listOf(
    "" to R.string.models_tinyasr_lang_auto,
    "ko" to R.string.language_korean,
    "en" to R.string.language_english,
    "ja" to R.string.language_japanese,
    "zh" to R.string.language_chinese,
)

private val COHERE_LANG_OPTIONS = listOf(
    "" to "auto",
    "ko" to "한국어 (ko)",
    "en" to "English (en)",
    "ja" to "日本語 (ja)",
    "zh" to "中文 (zh)",
    "ar" to "العربية (ar)",
    "de" to "Deutsch (de)",
    "el" to "Ελληνικά (el)",
    "es" to "Español (es)",
    "fr" to "Français (fr)",
    "it" to "Italiano (it)",
    "nl" to "Nederlands (nl)",
    "pl" to "Polski (pl)",
    "pt" to "Português (pt)",
    "vi" to "Tiếng Việt (vi)",
)

private val SENSE_VOICE_LANG_OPTIONS = listOf(
    "auto" to "",
    "ko" to "한국어 (ko)",
    "en" to "English (en)",
    "ja" to "日本語 (ja)",
    "zh" to "中文 (zh)",
    "yue" to "粵語 (yue)",
)

private val WHISPER_LANG_OPTIONS = listOf(
    "" to "",
    "ko" to "한국어 (ko)",
    "en" to "English (en)",
    "ja" to "日本語 (ja)",
    "zh" to "中文 (zh)",
    "es" to "Español (es)",
    "fr" to "Français (fr)",
    "de" to "Deutsch (de)",
    "it" to "Italiano (it)",
    "pt" to "Português (pt)",
    "ru" to "Русский (ru)",
    "vi" to "Tiếng Việt (vi)",
)

private val QWEN_ASR_LANG_OPTIONS = listOf(
    "" to "",
    "ko" to "한국어 (ko)",
    "en" to "English (en)",
    "ja" to "日本語 (ja)",
    "zh" to "中文 (zh)",
    "yue" to "粵語 (yue)",
    "es" to "Español (es)",
    "fr" to "Français (fr)",
    "de" to "Deutsch (de)",
)

private val QWEN_CHUNK_SECONDS = listOf(5, 10, 15, 20, 25, 30)
private val NEMOTRON_LATENCIES = listOf(160, 320, 560, 1120)
private val LLM_CONTEXT_SIZES = listOf(2_048u, 4_096u, 8_192u)
private val DIARIZATION_THRESHOLDS = listOf(0.3f, 0.5f, 0.7f, 0.9f)
private val DIARIZATION_MAX_SPEAKERS = listOf(0, 2, 3, 4, 5, 6, 7, 8)
private val THREAD_VALUES = listOf(0, 1, 2, 4, 6, 8)

@Composable
private fun threadOptions(defaultLabel: String): List<Pair<UByte, String>> = listOf(
    0.toUByte() to defaultLabel,
    1.toUByte() to "1",
    2.toUByte() to "2",
    4.toUByte() to "4",
    6.toUByte() to "6",
    8.toUByte() to "8",
)

@Composable
fun ModelsScreen(initialFilter: ModelFilter = ModelFilter.ALL) {
    val ui = LocalUi.current
    val manager = ui.services.models
    val settings by ui.data.settings.collectAsStateWithLifecycle()
    val states by manager.states.collectAsStateWithLifecycle()
    val orphans by manager.orphans.collectAsStateWithLifecycle()
    var filter by rememberSaveable(initialFilter) { mutableStateOf(initialFilter) }
    var deleting by rememberSaveable { mutableStateOf<String?>(null) }
    var downloading by rememberSaveable { mutableStateOf<String?>(null) }
    var packQuery by rememberSaveable { mutableStateOf("") }
    var moreExpanded by rememberSaveable { mutableStateOf(false) }

    val hasTinyAsr = manager.tinyAsrPacks.isNotEmpty()
    val hasDiarization = manager.diarizationModels.isNotEmpty()
    val allDownloadable = remember(manager.models, manager.tinyAsrPacks, manager.diarizationModels) {
        manager.models + manager.tinyAsrPacks + manager.diarizationModels
    }
    if (allDownloadable.isEmpty() && orphans.isEmpty()) {
        Screen(stringResource(R.string.models_title)) { padding ->
            Column(Modifier.padding(padding)) {
                Placeholder(
                    R.drawable.ic_download,
                    stringResource(R.string.models_none),
                    stringResource(R.string.models_none_hint),
                )
            }
        }
        return
    }

    val readyPackCount = remember(states) { readyTinyAsrPackCount(states) }
    val selectedSttId = effectiveOnDeviceSttId(manager.models, settings.onDeviceSttModel, states)
    val selectedLlmId = effectiveOnDeviceLlmId(manager.models, settings.onDeviceLlmModel)
    val tinyAsrDefaultExpanded = shouldExpandTinyAsrPacksByDefault(selectedSttId, readyPackCount)
    var tinyAsrExpanded by rememberSaveable(tinyAsrDefaultExpanded) {
        mutableStateOf(tinyAsrDefaultExpanded)
    }

    fun updateSettings(change: Settings.() -> Settings) = ui.act.run { ui.data.updateSettings(change) }
    fun selectStt(id: String) = updateSettings { copy(onDeviceSttModel = id) }
    fun selectLlm(id: String) = updateSettings { copy(onDeviceLlmModel = id) }

    val effectiveTinyLang = settings.modelOptions.tinyasr.language.ifBlank { settings.speechLanguage }
    val tinyAsrState = remember(effectiveTinyLang, states) {
        tinyAsrStatus(effectiveTinyLang, states)
    }
    val sttModels = remember(manager.models) { filterPlatformModels(manager.models, ModelFilter.STT) }
    val visibleSttCards = remember(sttModels, selectedSttId, settings.modelOptions.nemotron.latencyMs) {
        sttCardsForDisplay(sttModels, selectedSttId, settings.modelOptions.nemotron.latencyMs.toInt())
    }
    val llmModels = remember(manager.models) { filterPlatformModels(manager.models, ModelFilter.LLM) }
    val diarizationModels = remember(manager.diarizationModels) {
        filterPlatformModels(manager.diarizationModels, ModelFilter.DIARIZATION)
    }
    val featuredLlm = remember(manager.models) { featuredLlmModel(manager.models) }
    val overview = remember(
        manager.models,
        states,
        hasTinyAsr,
        effectiveTinyLang,
        selectedSttId,
        selectedLlmId,
        settings.diarizationEnabled,
        settings.diarizationEmbeddingModel,
    ) {
        buildModelOverviewSummary(
            models = manager.models,
            states = states,
            hasTinyAsr = hasTinyAsr,
            speechLanguage = effectiveTinyLang,
            selectedSttId = selectedSttId,
            selectedLlmId = selectedLlmId,
            diarizationEnabled = settings.diarizationEnabled,
            diarizationEmbedding = settings.diarizationEmbeddingModel,
        )
    }

    val allLangPacks = remember(manager.tinyAsrPacks, states) {
        sortTinyAsrLanguagePacks(
            TINYASR_LANGUAGE_PACK_IDS.values.mapNotNull { id ->
                manager.tinyAsrPacks.find { it.id == id }
            },
            states,
        )
    }
    val auxPacks = remember(manager.tinyAsrPacks) {
        manager.tinyAsrPacks.filter { it.id in TINYASR_AUX_IDS }
    }

    CardScreen(stringResource(R.string.models_title)) {
        ModelFilterBar(filter) { filter = it }
        ModelOverviewLine(overview, showDiarization = hasDiarization)
        Hint(stringResource(R.string.models_about))

        // 긴 목록을 내리지 않아도 권장 로컬 추론 모델(Gemma 4)을 첫 화면에서 바로 찾게 한다.
        if (filter == ModelFilter.ALL && featuredLlm != null) {
            FeaturedLlmCard(
                model = featuredLlm,
                state = states[featuredLlm.id] ?: ModelState.Missing,
                selected = selectedLlmId == featuredLlm.id,
                onDownload = { downloading = featuredLlm.id },
                onCancel = { manager.cancel(featuredLlm.id) },
                onSelect = { selectLlm(featuredLlm.id) },
                onViewAll = { filter = ModelFilter.LLM },
            )
        }

        // 1. 전사 모델 (STT)
        if ((filter == ModelFilter.ALL || filter == ModelFilter.STT) && (hasTinyAsr || visibleSttCards.isNotEmpty())) {
            Heading(R.string.models_group_stt)
            if (hasTinyAsr) {
                TinyAsrCard(
                    status = tinyAsrState,
                    packCount = readyPackCount,
                    selected = isTinyAsrModelId(selectedSttId),
                    settings = settings,
                    expanded = tinyAsrExpanded,
                    onToggleExpanded = { tinyAsrExpanded = !tinyAsrExpanded },
                    onSelect = { selectStt(TINYASR_MODEL_ID) },
                    langPacks = allLangPacks,
                    auxPacks = auxPacks,
                    states = states,
                    packQuery = packQuery,
                    onPackQueryChange = { packQuery = it },
                    moreExpanded = moreExpanded,
                    onExpandMore = { moreExpanded = true },
                    onDownload = { downloading = it },
                    onDelete = { deleting = it },
                    onUpdateSettings = ::updateSettings,
                )
            }
            for (model in visibleSttCards) {
                ModelCard(
                    model = model,
                    state = states[model.id] ?: ModelState.Missing,
                    selected = selectedSttId == model.id,
                    settings = settings,
                    onSelect = { selectStt(model.id) },
                    onDownload = { downloading = model.id },
                    onDelete = { deleting = model.id },
                    onUpdateSettings = ::updateSettings,
                )
            }
        }

        // 2. 추론 · 번역 모델 (LLM)
        if (filter == ModelFilter.ALL || filter == ModelFilter.LLM) {
            if (llmModels.isNotEmpty()) {
                Heading(R.string.models_group_llm)
                for (model in llmModels) {
                    ModelCard(
                        model = model,
                        state = states[model.id] ?: ModelState.Missing,
                        selected = selectedLlmId == model.id,
                        settings = settings,
                        onSelect = { selectLlm(model.id) },
                        onDownload = { downloading = model.id },
                        onDelete = { deleting = model.id },
                        onUpdateSettings = ::updateSettings,
                    )
                }
            } else if (filter == ModelFilter.LLM) {
                Placeholder(
                    R.drawable.ic_box,
                    stringResource(R.string.models_none),
                    stringResource(R.string.models_none_hint),
                )
            }
        }

        // 3. 공용 화자 구분 모델 (Diarization)
        if (filter == ModelFilter.ALL || filter == ModelFilter.DIARIZATION) {
            if (diarizationModels.isNotEmpty()) {
                Heading(R.string.models_group_diarization)
                NoticeCard(
                    R.drawable.ic_users,
                    stringResource(R.string.models_diarization_about),
                    tint = MaterialTheme.colorScheme.primary,
                )
                DiarizationSettingsSection(settings = settings, onUpdateSettings = ::updateSettings)
                val activeEmbeddingId = diarizationEmbeddingModelId(settings.diarizationEmbeddingModel)
                for (model in diarizationModels) {
                    val isEmbedding = model.id == DIARIZATION_CAMPPLUS_ID || model.id == DIARIZATION_TITANET_ID
                    DiarizationModelCard(
                        model = model,
                        state = states[model.id] ?: ModelState.Missing,
                        selectedEmbedding = if (isEmbedding) model.id == activeEmbeddingId else null,
                        onSelectEmbedding = if (isEmbedding) {
                            {
                                val embKey = if (model.id == DIARIZATION_TITANET_ID) "titanet" else "campplus"
                                updateSettings { updateDiarizationSettings(this, embeddingModel = embKey) }
                            }
                        } else {
                            null
                        },
                        onDownload = { downloading = model.id },
                        onDelete = { deleting = model.id },
                    )
                }
            } else if (filter == ModelFilter.DIARIZATION) {
                Placeholder(
                    R.drawable.ic_users,
                    stringResource(R.string.models_diarization_empty),
                    stringResource(R.string.models_none_hint),
                )
            }
        }

        if (filter == ModelFilter.ALL && orphans.isNotEmpty()) {
            Heading(R.string.models_orphans)
            Hint(stringResource(R.string.models_orphans_hint))
            for ((id, bytes) in orphans) {
                AppCard {
                    Line(id, LocalResources.current.megabytes(bytes)) {
                        TextAction(R.string.common_delete, danger = true) { deleting = id }
                    }
                }
            }
        }
    }

    allDownloadable.find { it.id == downloading }?.let { model ->
        val context = LocalContext.current
        val resources = LocalResources.current
        val metered = remember(model.id) {
            context.getSystemService(ConnectivityManager::class.java).isActiveNetworkMetered
        }
        val extraIds = remember(model.id, states, effectiveTinyLang) {
            requiredTinyAsrExtras(model.id, states, effectiveTinyLang)
        }
        val extras = remember(extraIds, manager.tinyAsrPacks) {
            extraIds.mapNotNull { id -> manager.tinyAsrPacks.find { it.id == id } }
        }
        val totalBytes = model.downloadBytes + extras.sumOf { it.downloadBytes }
        ConfirmDialog(
            stringResource(R.string.models_confirm_title, model.name),
            listOfNotNull(
                stringResource(R.string.models_confirm_body, resources.megabytes(model.downloadBytes)),
                if (extras.isNotEmpty()) {
                    stringResource(
                        R.string.models_tinyasr_extras_confirm,
                        extras.joinToString(", ") { it.name },
                        resources.megabytes(totalBytes),
                    )
                } else {
                    null
                },
                if (metered) stringResource(R.string.models_confirm_metered) else null,
            ).joinToString("\n\n"),
            R.string.models_download,
            danger = false,
            onDismiss = { downloading = null },
        ) {
            manager.download(model.id)
            for (extra in extras) manager.download(extra.id)
        }
    }
    deleting?.takeIf { it in orphans }?.let { id ->
        ConfirmDialog(
            stringResource(R.string.models_delete_title, id),
            stringResource(R.string.models_orphan_delete_body),
            R.string.common_delete,
            onDismiss = { deleting = null },
        ) { manager.delete(id) }
    }
    allDownloadable.find { it.id == deleting }?.let { model ->
        ConfirmDialog(
            stringResource(R.string.models_delete_title, model.name),
            stringResource(R.string.models_delete_body),
            R.string.common_delete,
            onDismiss = { deleting = null },
        ) { manager.delete(model.id) }
    }
}

@Composable
private fun ModelFilterBar(filter: ModelFilter, onSelect: (ModelFilter) -> Unit) = CappedText {
    SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().height(IntrinsicSize.Max)) {
        val colors = SegmentedButtonDefaults.colors(
            activeContainerColor = MaterialTheme.colorScheme.primaryContainer,
            activeContentColor = MaterialTheme.colorScheme.onPrimaryContainer,
        )
        ModelFilter.entries.forEachIndexed { index, option ->
            SegmentedButton(
                selected = filter == option,
                onClick = { onSelect(option) },
                shape = SegmentedButtonDefaults.itemShape(index, ModelFilter.entries.size),
                modifier = Modifier.fillMaxHeight(),
                colors = colors,
                icon = {},
            ) {
                Text(
                    stringResource(option.labelRes),
                    textAlign = TextAlign.Center,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
private fun ModelOverviewLine(overview: ModelOverviewSummary, showDiarization: Boolean) {
    val sttText = when {
        overview.sttName == null -> stringResource(R.string.models_summary_none)
        overview.sttReady && overview.sttPackCount > 0 ->
            stringResource(R.string.models_summary_stt_ready, overview.sttName, overview.sttPackCount)
        overview.sttReady ->
            stringResource(R.string.models_summary_stt_ready_single, overview.sttName)
        else -> stringResource(R.string.models_summary_missing, overview.sttName)
    }
    val llmText = when {
        overview.llmName == null -> stringResource(R.string.models_summary_none)
        overview.llmReady -> stringResource(R.string.models_summary_llm_ready, overview.llmName)
        overview.llmRecommended -> stringResource(R.string.models_summary_llm_recommended, overview.llmName)
        else -> stringResource(R.string.models_summary_missing, overview.llmName)
    }
    if (showDiarization) {
        val embLabel = if (overview.diarizationEmbedding == "titanet") "TitaNet" else "CAM++"
        val diarText = when {
            !overview.diarizationEnabled -> stringResource(R.string.models_summary_diar_off)
            overview.diarizationReady -> stringResource(R.string.models_summary_diar_ready, embLabel)
            else -> stringResource(R.string.models_summary_diar_missing, embLabel)
        }
        Hint(stringResource(R.string.models_summary_line_with_diar, sttText, llmText, diarText))
    } else {
        Hint(stringResource(R.string.models_summary_line, sttText, llmText))
    }
}

@Composable
private fun RecommendedBadge() {
    val scheme = MaterialTheme.colorScheme
    Surface(
        shape = MaterialTheme.shapes.small,
        color = scheme.primaryContainer,
        contentColor = scheme.onPrimaryContainer,
    ) {
        Text(
            stringResource(R.string.models_recommended),
            Modifier.padding(horizontal = Space.s, vertical = Space.hair),
            style = MaterialTheme.typography.labelMedium,
        )
    }
}

/** 카드 안에서 중첩 카드 없이 고RAM 경고 등을 표시하는 톤 분리 줄. */
@Composable
private fun InlineWarningRow(text: String) {
    val scheme = MaterialTheme.colorScheme
    Row(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(InnerCorner))
            .background(scheme.warnContainer)
            .padding(horizontal = Space.m, vertical = Space.s),
        horizontalArrangement = Arrangement.spacedBy(Space.s),
        verticalAlignment = Alignment.Top,
    ) {
        AppIcon(
            R.drawable.ic_triangle_exclamation_point,
            null,
            Modifier.padding(top = Space.hair),
            tint = scheme.onWarnContainer,
        )
        Text(
            text,
            Modifier.weight(1f),
            style = MaterialTheme.typography.bodyMedium,
            color = scheme.onWarnContainer,
        )
    }
}

/** 모델 카드 하위 설정 아코디언. 테두리·그림자·카드 중첩 대신 `InnerCorner`와 바탕색 차이로 구분한다. */
@Composable
private fun ModelSubSettingsAccordion(
    title: String,
    subtitle: String?,
    expanded: Boolean,
    onToggle: () -> Unit,
    content: @Composable ColumnScope.() -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    Column(
        Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(Space.hair),
    ) {
        Row(
            Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(InnerCorner))
                .background(scheme.surfaceContainerHigh)
                .clickable(role = Role.Button, onClick = onToggle)
                .heightIn(min = Sizes.touch)
                .padding(horizontal = Space.m, vertical = Space.s),
            horizontalArrangement = Arrangement.spacedBy(Space.s),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            AppIcon(R.drawable.ic_sliders_horizontal, null, tint = scheme.primary)
            Column(Modifier.weight(1f)) {
                Text(title, style = MaterialTheme.typography.titleSmall, color = scheme.onSurface)
                if (!subtitle.isNullOrBlank()) {
                    Hint(subtitle)
                }
            }
            AppIcon(
                R.drawable.ic_chevron_right,
                null,
                Modifier.rotate(if (expanded) 90f else 0f),
                tint = scheme.onSurfaceVariant,
            )
        }
        if (expanded) {
            Column(
                Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(InnerCorner))
                    .background(scheme.surfaceContainerLow),
                verticalArrangement = Arrangement.spacedBy(Space.hair),
                content = content,
            )
        }
    }
}

/** 상단 바로가기 카드 버튼에 쓸 짧은 모델명(예: `Gemma 4 E2B` → `E2B`). */
internal fun featuredLlmShortName(model: ModelInfo): String =
    model.name.removePrefix("Gemma 4 ").trim().ifEmpty { model.name }

@Composable
private fun FeaturedLlmCard(
    model: ModelInfo,
    state: ModelState,
    selected: Boolean,
    onDownload: () -> Unit,
    onCancel: () -> Unit,
    onSelect: () -> Unit,
    onViewAll: () -> Unit,
) {
    val resources = LocalResources.current
    val memoryHint = llmMemoryHint(resources, model)
    val shortName = featuredLlmShortName(model)
    AppCard {
        Column(Modifier.padding(Space.l), Arrangement.spacedBy(Space.s)) {
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    stringResource(R.string.models_llm_quick_title),
                    Modifier.weight(1f),
                    style = MaterialTheme.typography.titleMedium,
                )
                if (model.recommended) RecommendedBadge()
            }
            Hint(
                listOfNotNull(
                    model.name,
                    stringResource(R.string.models_download_size, resources.memoryAmount(model.downloadBytes)),
                    memoryHint,
                ).joinToString(" · "),
            )
            Hint(stringResource(R.string.models_llm_quick_hint))
            when (state) {
                ModelState.Ready -> if (selected) {
                    Hint(stringResource(R.string.models_selected_for_llm), color = MaterialTheme.colorScheme.ok)
                }
                is ModelState.Downloading -> {
                    if (state.total > 0) {
                        val done = state.received.toFloat() / state.total
                        LinearProgressIndicator({ done }, Modifier.fillMaxWidth())
                        Hint(
                            stringResource(
                                R.string.models_progress,
                                resources.megabytes(state.received),
                                resources.megabytes(state.total),
                                (done * 100).toInt(),
                            ),
                        )
                    } else {
                        LinearProgressIndicator(Modifier.fillMaxWidth())
                        Hint(resources.megabytes(state.received))
                    }
                }
                ModelState.Installing -> {
                    LinearProgressIndicator(Modifier.fillMaxWidth())
                    Hint(stringResource(R.string.models_installing))
                }
                is ModelState.Failed -> {
                    if (selected) {
                        Hint(stringResource(R.string.models_selected_for_llm_missing), color = MaterialTheme.colorScheme.warn)
                    }
                    Hint(stringResource(state.reason.text()), color = MaterialTheme.colorScheme.error)
                }
                ModelState.Missing -> if (selected) {
                    Hint(stringResource(R.string.models_selected_for_llm_missing), color = MaterialTheme.colorScheme.warn)
                }
            }
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(Space.s),
                itemVerticalAlignment = Alignment.CenterVertically,
            ) {
                // `Download` 정확 일치 검색을 쓰는 기존 ScreensTest(STT 첫 다운로드 버튼)와 충돌하지 않도록 모델명을 포함한 라벨을 쓴다.
                when (state) {
                    ModelState.Missing, is ModelState.Failed -> FilledTonalButton(
                        onClick = onDownload,
                        shapes = ButtonDefaults.shapes(),
                        modifier = Modifier.heightIn(min = Sizes.touch),
                    ) {
                        Text(stringResource(R.string.models_llm_quick_install, shortName), textAlign = TextAlign.Center)
                    }
                    ModelState.Ready -> if (!selected) {
                        FilledTonalButton(
                            onClick = onSelect,
                            shapes = ButtonDefaults.shapes(),
                            modifier = Modifier.heightIn(min = Sizes.touch),
                        ) {
                            Text(stringResource(R.string.models_llm_quick_use, shortName), textAlign = TextAlign.Center)
                        }
                    }
                    is ModelState.Downloading -> SideButton(R.string.common_cancel, onClick = onCancel)
                    ModelState.Installing -> Unit
                }
                TextAction(R.string.models_llm_view_all, onClick = onViewAll)
            }
        }
    }
}

@Composable
private fun TinyAsrCard(
    status: TinyAsrStatus,
    packCount: Int,
    selected: Boolean,
    settings: Settings,
    expanded: Boolean,
    onToggleExpanded: () -> Unit,
    onSelect: () -> Unit,
    langPacks: List<ModelInfo>,
    auxPacks: List<ModelInfo>,
    states: Map<String, ModelState>,
    packQuery: String,
    onPackQueryChange: (String) -> Unit,
    moreExpanded: Boolean,
    onExpandMore: () -> Unit,
    onDownload: (String) -> Unit,
    onDelete: (String) -> Unit,
    onUpdateSettings: (Settings.() -> Settings) -> Unit,
) {
    val statusText = when (status) {
        TinyAsrStatus.READY -> stringResource(R.string.models_tinyasr_status_ready, packCount)
        TinyAsrStatus.MISSING_PACK -> stringResource(R.string.models_tinyasr_status_missing_pack)
        TinyAsrStatus.MISSING_VAD -> stringResource(R.string.models_tinyasr_status_missing_vad)
        TinyAsrStatus.MISSING_LID -> stringResource(R.string.models_tinyasr_status_missing_lid)
        TinyAsrStatus.UNSUPPORTED_LANGUAGE -> stringResource(R.string.models_tinyasr_status_unsupported_lang)
    }
    val statusColor = when (status) {
        TinyAsrStatus.READY -> MaterialTheme.colorScheme.ok
        TinyAsrStatus.MISSING_LID, TinyAsrStatus.MISSING_VAD -> MaterialTheme.colorScheme.warn
        TinyAsrStatus.MISSING_PACK, TinyAsrStatus.UNSUPPORTED_LANGUAGE -> MaterialTheme.colorScheme.onSurfaceVariant
    }
    val subtitle = if (expanded) {
        stringResource(R.string.models_sub_settings_hide)
    } else if (packCount > 0) {
        stringResource(R.string.models_tinyasr_packs_collapsed_count, packCount)
    } else {
        stringResource(R.string.models_tinyasr_packs_collapsed_hint)
    }
    val effectiveLang = settings.modelOptions.tinyasr.language.ifBlank { settings.speechLanguage }
    val tinyThreads = settings.modelOptions.tinyasr.threads.let {
        if (it == 0.toUByte()) settings.tinyasrThreads else it
    }
    val tinyThreadOptions = listOf(
        0.toUByte() to stringResource(R.string.models_tinyasr_threads_auto),
        1.toUByte() to stringResource(R.string.models_tinyasr_threads_1),
        2.toUByte() to "2",
        4.toUByte() to "4",
        6.toUByte() to "6",
        8.toUByte() to stringResource(R.string.models_tinyasr_threads_8),
    )

    AppCard {
        Column(Modifier.padding(Space.l), Arrangement.spacedBy(Space.s)) {
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    stringResource(R.string.models_tinyasr_name),
                    Modifier.weight(1f),
                    style = MaterialTheme.typography.titleMedium,
                )
                RecommendedBadge()
            }
            Hint(stringResource(R.string.models_tinyasr_badge))
            Hint(stringResource(R.string.models_tinyasr_specs))
            Hint(statusText, color = statusColor)
            if (status == TinyAsrStatus.MISSING_LID) {
                InlineWarningRow(stringResource(R.string.models_tinyasr_lid_notice))
            }
            if (selected) {
                val ready = status == TinyAsrStatus.READY
                Hint(
                    stringResource(if (ready) R.string.models_selected_for_stt else R.string.models_selected_for_stt_missing),
                    color = if (ready) MaterialTheme.colorScheme.ok else MaterialTheme.colorScheme.warn,
                )
            } else {
                SideButton(R.string.models_use_for_stt, onClick = onSelect)
            }

            // TinyASR 종속 설정(언어 고정·스레드·보조 파일·38개 언어팩)을 카드 하위 아코디언에 모은다.
            ModelSubSettingsAccordion(
                title = stringResource(R.string.models_tinyasr_sub_settings_toggle),
                subtitle = subtitle,
                expanded = expanded,
                onToggle = onToggleExpanded,
            ) {
                ChoiceLine(
                    stringResource(R.string.models_tinyasr_fixed_lang),
                    effectiveLang,
                    TINYASR_LANG_OPTIONS.map { (code, res) -> code to stringResource(res) },
                ) { lang ->
                    onUpdateSettings { updateTinyAsrLanguage(this, lang) }
                }
                Hint(
                    stringResource(R.string.models_tinyasr_fixed_lang_hint),
                    Modifier.padding(horizontal = Space.l, vertical = Space.xs),
                )
                ChoiceLine(
                    stringResource(R.string.models_tinyasr_threads),
                    tinyThreads,
                    tinyThreadOptions,
                ) { threads ->
                    onUpdateSettings { updateTinyAsrThreads(this, threads) }
                }
                Hint(
                    stringResource(R.string.models_tinyasr_threads_hint),
                    Modifier.padding(horizontal = Space.l, vertical = Space.xs),
                )
                if (langPacks.isNotEmpty()) {
                    Heading(
                        R.string.models_tinyasr_packs,
                        Modifier.padding(horizontal = Space.l, vertical = Space.xs),
                    )
                    val searching = packQuery.isNotBlank()
                    val filteredPacks = remember(langPacks, packQuery) {
                        if (searching) {
                            langPacks.filter { tinyAsrPackMatchesQuery(it.id, packQuery) }
                        } else {
                            langPacks
                        }
                    }
                    OutlinedTextField(
                        value = packQuery,
                        onValueChange = onPackQueryChange,
                        modifier = Modifier.fillMaxWidth().padding(horizontal = Space.l, vertical = Space.xs),
                        label = { Text(stringResource(R.string.models_tinyasr_search_hint)) },
                        leadingIcon = { AppIcon(R.drawable.ic_search, null) },
                        trailingIcon = if (searching) {
                            { IconAction(R.drawable.ic_x, R.string.history_search_close) { onPackQueryChange("") } }
                        } else {
                            null
                        },
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                    )
                    val shownPacks = if (searching || moreExpanded) {
                        filteredPacks
                    } else {
                        filteredPacks.take(8)
                    }
                    if (filteredPacks.isEmpty()) {
                        Hint(
                            stringResource(R.string.models_tinyasr_search_empty, packQuery.trim()),
                            Modifier.padding(Space.l),
                        )
                    } else {
                        for (pack in shownPacks) {
                            PackRow(
                                model = pack,
                                state = states[pack.id] ?: ModelState.Missing,
                                onDownload = { onDownload(pack.id) },
                                onDelete = { onDelete(pack.id) },
                            )
                        }
                        if (!searching && filteredPacks.size > shownPacks.size) {
                            Row(
                                Modifier
                                    .fillMaxWidth()
                                    .clickable(onClick = onExpandMore)
                                    .heightIn(min = Sizes.touch)
                                    .padding(horizontal = Space.l, vertical = Space.m),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(
                                    stringResource(R.string.models_tinyasr_more_packs, filteredPacks.size - shownPacks.size),
                                    style = MaterialTheme.typography.titleSmall,
                                    color = MaterialTheme.colorScheme.primary,
                                )
                                AppIcon(R.drawable.ic_chevron_right, null)
                            }
                        }
                    }
                }
                if (auxPacks.isNotEmpty()) {
                    Heading(
                        R.string.models_tinyasr_aux,
                        Modifier.padding(horizontal = Space.l, vertical = Space.xs),
                    )
                    for (pack in auxPacks) {
                        PackRow(
                            model = pack,
                            state = states[pack.id] ?: ModelState.Missing,
                            onDownload = { onDownload(pack.id) },
                            onDelete = { onDelete(pack.id) },
                        )
                    }
                }
            }
        }
    }
}

private fun isPackActive(state: ModelState?): Boolean = when (state) {
    ModelState.Ready, ModelState.Installing, is ModelState.Downloading -> true
    else -> false
}

private fun llmMemoryHint(resources: Resources, model: ModelInfo): String? = when {
    model.memoryBytes <= 0L -> null
    model.cpuMemoryBytes > model.memoryBytes -> resources.getString(
        R.string.models_llm_memory_gpu_cpu,
        resources.memoryAmount(model.memoryBytes),
        resources.memoryAmount(model.cpuMemoryBytes),
    )
    else -> resources.getString(R.string.models_llm_memory_single, resources.memoryAmount(model.memoryBytes))
}

@Composable
private fun PackRow(
    model: ModelInfo,
    state: ModelState,
    onDownload: () -> Unit,
    onDelete: () -> Unit,
) {
    val manager = LocalUi.current.services.models
    val resources = LocalResources.current
    val description = tinyAsrPackLabel(model.id)
        ?: tinyAsrPackDescription(model.id)?.let { stringResource(it) }
    val sizeText = stringResource(R.string.models_download_size, resources.megabytes(model.downloadBytes))
    val subtitle = listOfNotNull(description, sizeText).joinToString(" · ")
    Column(Modifier.fillMaxWidth().padding(horizontal = Space.l, vertical = Space.s), Arrangement.spacedBy(Space.s)) {
        Text(model.name, style = MaterialTheme.typography.titleMedium)
        Hint(subtitle)
        ModelStateControls(model, state, manager, onDownload, onDelete)
    }
}

@Composable
private fun ModelCard(
    model: ModelInfo,
    state: ModelState,
    selected: Boolean?,
    settings: Settings,
    onSelect: (() -> Unit)?,
    onDownload: () -> Unit,
    onDelete: () -> Unit,
    onUpdateSettings: (Settings.() -> Settings) -> Unit,
) {
    val manager = LocalUi.current.services.models
    val resources = LocalResources.current
    val isCohere = model.id == COHERE_NANO_MODEL_ID
    val isSenseVoice = model.id == SENSE_VOICE_MODEL_ID
    val isQwenAsr = model.id == QWEN3_ASR_06B_MODEL_ID
    val isWhisperSmall = model.id == WHISPER_SMALL_MODEL_ID
    val isWhisperTurbo = model.id == WHISPER_TURBO_MODEL_ID
    val isNemotron = isNemotronModelId(model.id)
    val isLlm = model.kind == ModelKind.LLM
    val isGgufLlm = isLlm && isLlamaModelId(model.id)
    val hasSubSettings = isCohere || isSenseVoice || isQwenAsr || isWhisperSmall || isWhisperTurbo || isNemotron || isLlm
    var expanded by rememberSaveable(model.id) { mutableStateOf(false) }

    val selectedLabel = if (isLlm) R.string.models_selected_for_llm else R.string.models_selected_for_stt
    val selectedMissingLabel = if (isLlm) R.string.models_selected_for_llm_missing else R.string.models_selected_for_stt_missing
    val useLabel = if (isLlm) R.string.models_use_for_llm else R.string.models_use_for_stt

    AppCard {
        Column(Modifier.padding(Space.l), Arrangement.spacedBy(Space.s)) {
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    if (isNemotron) stringResource(R.string.models_nemotron_group_name) else model.name,
                    Modifier.weight(1f),
                    style = MaterialTheme.typography.titleMedium,
                )
                if (model.recommended && !isNemotron) RecommendedBadge()
            }
            Hint(
                when {
                    isCohere -> stringResource(R.string.models_cohere_nano_badge)
                    isSenseVoice -> stringResource(R.string.models_sense_voice_badge)
                    isQwenAsr -> stringResource(R.string.models_qwen3_asr_badge)
                    isWhisperSmall -> stringResource(R.string.models_whisper_small_badge)
                    isWhisperTurbo -> stringResource(R.string.models_whisper_turbo_badge)
                    isNemotron -> stringResource(R.string.models_nemotron_badge)
                    else -> listOfNotNull(
                        stringResource(R.string.models_download_size, resources.memoryAmount(model.downloadBytes)),
                        if (isLlm) llmMemoryHint(resources, model) else null,
                    ).joinToString(" · ")
                },
            )
            when {
                isCohere -> {
                    Hint(stringResource(R.string.models_cohere_nano_specs))
                    Hint(stringResource(R.string.models_cohere_nano_lang_note))
                }
                isSenseVoice -> {
                    Hint(stringResource(R.string.models_sense_voice_specs))
                    Hint(stringResource(R.string.models_sense_voice_note))
                }
                isQwenAsr -> Hint(stringResource(R.string.models_qwen3_asr_specs))
                isWhisperSmall -> Hint(stringResource(R.string.models_whisper_small_specs))
                isWhisperTurbo -> Hint(stringResource(R.string.models_whisper_turbo_specs))
                isNemotron -> {
                    Hint(stringResource(R.string.models_nemotron_specs))
                    Hint(stringResource(R.string.models_nemotron_legacy_note))
                }
            }
            if (isLlm) {
                Hint(stringResource(if (isGgufLlm) R.string.models_llm_purpose_gguf else R.string.models_llm_purpose))
                when (model.id) {
                    "gemma-4-e2b" -> Hint(stringResource(R.string.models_gemma_e2b_note))
                    "gemma-4-e4b" -> Hint(stringResource(R.string.models_gemma_e4b_note))
                    GEMMA_4_E2B_GGUF_MODEL_ID -> Hint(stringResource(R.string.models_gemma_e2b_gguf_note))
                    QWEN_3_5_2B_GGUF_MODEL_ID -> Hint(stringResource(R.string.models_qwen35_2b_note))
                    QWEN_3_5_4B_GGUF_MODEL_ID -> Hint(stringResource(R.string.models_qwen35_4b_note))
                    HY_MT3_1_8B_GGUF_MODEL_ID -> Hint(stringResource(R.string.models_hymt3_18b_note))
                }
            }
            if (model.highMemoryWarning && model.memoryBytes > 0L) {
                InlineWarningRow(stringResource(R.string.models_high_ram_banner, resources.memoryAmount(model.memoryBytes)))
            }
            val showSelectButton = selected == false && onSelect != null
            if (selected == true) {
                val missing = state != ModelState.Ready
                Hint(
                    stringResource(if (missing) selectedMissingLabel else selectedLabel),
                    color = if (missing) MaterialTheme.colorScheme.warn else MaterialTheme.colorScheme.ok,
                )
            }
            ModelStateControls(
                model = model,
                state = state,
                manager = manager,
                onDownload = onDownload,
                onDelete = onDelete,
                extraAction = if (showSelectButton) {
                    // 미설치 카드에서는 Download를 단일 주 동작으로 두고 사전 선택은 보조 텍스트 액션으로 낮춘다.
                    if (state == ModelState.Ready) {
                        { SideButton(useLabel, onClick = onSelect) }
                    } else {
                        { TextAction(useLabel, onClick = onSelect) }
                    }
                } else {
                    null
                },
            )
            if (hasSubSettings) {
                val summary = subSettingsSummary(model, settings)
                ModelSubSettingsAccordion(
                    title = stringResource(R.string.models_sub_settings_toggle),
                    subtitle = if (expanded) stringResource(R.string.models_sub_settings_hide) else summary,
                    expanded = expanded,
                    onToggle = { expanded = !expanded },
                ) {
                    when {
                        isCohere -> CohereSubSettings(settings, onUpdateSettings)
                        isSenseVoice -> SenseVoiceSubSettings(settings, onUpdateSettings)
                        isQwenAsr -> QwenAsrSubSettings(settings, onUpdateSettings)
                        isWhisperSmall || isWhisperTurbo -> WhisperSubSettings(settings, onUpdateSettings)
                        isNemotron -> NemotronSubSettings(settings, onUpdateSettings)
                        isLlm -> LocalLlmSubSettings(model, settings, onUpdateSettings)
                    }
                }
            }
        }
    }
}

@Composable
private fun subSettingsSummary(model: ModelInfo, settings: Settings): String = when {
    model.id == COHERE_NANO_MODEL_ID -> {
        val opt = settings.modelOptions.cohere
        val lang = opt.language.ifBlank { stringResource(R.string.models_opt_language_auto) }
        val threads = if (opt.threads == 0.toUByte()) stringResource(R.string.models_opt_threads_auto) else opt.threads.toString()
        "$lang · $threads"
    }
    model.id == SENSE_VOICE_MODEL_ID -> {
        val opt = settings.modelOptions.senseVoice
        val lang = opt.language.ifBlank { "auto" }
        val threads = if (opt.threads == 0.toUByte()) stringResource(R.string.models_opt_threads_auto) else opt.threads.toString()
        "$lang · $threads"
    }
    model.id == QWEN3_ASR_06B_MODEL_ID -> {
        val opt = settings.modelOptions.qwenAsr
        val chunk = opt.chunkSeconds.toInt().let { if (it == 0) 25 else it }
        stringResource(R.string.models_opt_chunk_seconds_value, chunk)
    }
    model.id == WHISPER_SMALL_MODEL_ID || model.id == WHISPER_TURBO_MODEL_ID -> {
        val opt = settings.modelOptions.whisper
        val lang = opt.language.ifBlank { stringResource(R.string.models_opt_language_auto) }
        val threads = if (opt.threads == 0.toUByte()) stringResource(R.string.models_opt_threads_auto) else opt.threads.toString()
        "$lang · $threads"
    }
    isNemotronModelId(model.id) -> {
        val latency = settings.modelOptions.nemotron.latencyMs.toInt().let { if (it == 0) 560 else it }
        stringResource(R.string.models_opt_nemotron_latency_value, latency)
    }
    model.kind == ModelKind.LLM -> {
        val opt = settings.modelOptions.llm
        val ctx = opt.contextSize.let { if (it == 0u) 4_096u else it.coerceIn(1_024u, 8_192u) }
        stringResource(R.string.models_opt_context_size_value, ctx.toInt())
    }
    else -> ""
}

@Composable
private fun CohereSubSettings(settings: Settings, onUpdateSettings: (Settings.() -> Settings) -> Unit) {
    val opt = settings.modelOptions.cohere
    val autoDeviceLabel = stringResource(R.string.models_opt_language_auto_device)
    ChoiceLine(
        stringResource(R.string.models_opt_language),
        opt.language,
        COHERE_LANG_OPTIONS.map { (code, label) -> code to if (code.isEmpty()) autoDeviceLabel else label },
    ) { lang -> onUpdateSettings { updateCohereOptions(this, language = lang) } }
    SwitchLine(
        stringResource(R.string.models_opt_use_punct),
        stringResource(R.string.models_opt_use_punct_hint),
        opt.usePunct,
    ) { checked -> onUpdateSettings { updateCohereOptions(this, usePunct = checked) } }
    SwitchLine(
        stringResource(R.string.models_opt_use_itn),
        stringResource(R.string.models_opt_use_itn_hint),
        opt.useItn,
    ) { checked -> onUpdateSettings { updateCohereOptions(this, useItn = checked) } }
    ChoiceLine(
        stringResource(R.string.models_opt_threads),
        opt.threads,
        threadOptions(stringResource(R.string.models_opt_threads_default, 2)),
    ) { threads -> onUpdateSettings { updateCohereOptions(this, threads = threads) } }
}

@Composable
private fun SenseVoiceSubSettings(settings: Settings, onUpdateSettings: (Settings.() -> Settings) -> Unit) {
    val opt = settings.modelOptions.senseVoice
    val autoLabel = stringResource(R.string.models_opt_language_auto)
    val current = opt.language.ifBlank { "auto" }
    ChoiceLine(
        stringResource(R.string.models_opt_language),
        current,
        SENSE_VOICE_LANG_OPTIONS.map { (code, label) -> code to if (code == "auto") autoLabel else label },
    ) { lang -> onUpdateSettings { updateSenseVoiceOptions(this, language = lang) } }
    SwitchLine(
        stringResource(R.string.models_opt_use_itn),
        stringResource(R.string.models_opt_use_itn_hint),
        opt.useItn,
    ) { checked -> onUpdateSettings { updateSenseVoiceOptions(this, useItn = checked) } }
    ChoiceLine(
        stringResource(R.string.models_opt_threads),
        opt.threads,
        threadOptions(stringResource(R.string.models_opt_threads_default, 2)),
    ) { threads -> onUpdateSettings { updateSenseVoiceOptions(this, threads = threads) } }
}

@Composable
private fun WhisperSubSettings(settings: Settings, onUpdateSettings: (Settings.() -> Settings) -> Unit) {
    val opt = settings.modelOptions.whisper
    val autoLabel = stringResource(R.string.models_opt_language_auto)
    ChoiceLine(
        stringResource(R.string.models_opt_language),
        opt.language,
        WHISPER_LANG_OPTIONS.map { (code, label) -> code to if (code.isEmpty()) autoLabel else label },
    ) { lang -> onUpdateSettings { updateWhisperOptions(this, language = lang) } }
    ChoiceLine(
        stringResource(R.string.models_opt_threads),
        opt.threads,
        threadOptions(stringResource(R.string.models_opt_threads_default, 2)),
    ) { threads -> onUpdateSettings { updateWhisperOptions(this, threads = threads) } }
}

@Composable
private fun QwenAsrSubSettings(settings: Settings, onUpdateSettings: (Settings.() -> Settings) -> Unit) {
    val opt = settings.modelOptions.qwenAsr
    val autoLabel = stringResource(R.string.models_opt_language_auto)
    val chunk = opt.chunkSeconds.toInt().let { if (it == 0) 25 else it.coerceIn(5, 30) }
    ChoiceLine(
        stringResource(R.string.models_opt_language),
        opt.language,
        QWEN_ASR_LANG_OPTIONS.map { (code, label) -> code to if (code.isEmpty()) autoLabel else label },
    ) { lang -> onUpdateSettings { updateQwenAsrOptions(this, language = lang) } }
    ChoiceLine(
        stringResource(R.string.models_opt_chunk_seconds),
        chunk,
        QWEN_CHUNK_SECONDS.map { sec -> sec to stringResource(R.string.models_opt_chunk_seconds_value, sec) },
    ) { sec -> onUpdateSettings { updateQwenAsrOptions(this, chunkSeconds = sec.toUByte()) } }
    Hint(
        stringResource(R.string.models_opt_chunk_seconds_hint),
        Modifier.padding(horizontal = Space.l, vertical = Space.xs),
    )
    ChoiceLine(
        stringResource(R.string.models_opt_threads),
        opt.threads,
        threadOptions(stringResource(R.string.models_opt_threads_default, 2)),
    ) { threads -> onUpdateSettings { updateQwenAsrOptions(this, threads = threads) } }
    HotwordsField(opt.hotwords) { saved ->
        onUpdateSettings { updateQwenAsrOptions(this, hotwords = saved) }
    }
}

@Composable
private fun HotwordsField(saved: String, onSave: (String) -> Unit) {
    var draft by rememberSaveable(saved) { mutableStateOf(saved) }
    Column(Modifier.padding(horizontal = Space.l, vertical = Space.s)) {
        OutlinedTextField(
            value = draft,
            onValueChange = { draft = it },
            modifier = Modifier.fillMaxWidth(),
            label = { Text(stringResource(R.string.models_opt_hotwords)) },
            supportingText = { Text(stringResource(R.string.models_opt_hotwords_hint)) },
            singleLine = true,
            keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Done),
        )
        if (draft.trim() != saved) {
            TextAction(R.string.common_save) { onSave(draft.trim()) }
        }
    }
}

@Composable
private fun NemotronSubSettings(settings: Settings, onUpdateSettings: (Settings.() -> Settings) -> Unit) {
    val opt = settings.modelOptions.nemotron
    val latency = opt.latencyMs.toInt().let { if (it in NEMOTRON_LATENCIES) it else 560 }
    ChoiceLine(
        stringResource(R.string.models_opt_nemotron_latency),
        latency,
        NEMOTRON_LATENCIES.map { ms -> ms to stringResource(R.string.models_opt_nemotron_latency_value, ms) },
    ) { ms -> onUpdateSettings { updateNemotronOptions(this, latencyMs = ms.toUShort()) } }
    Hint(
        stringResource(R.string.models_opt_nemotron_latency_hint),
        Modifier.padding(horizontal = Space.l, vertical = Space.xs),
    )
    ChoiceLine(
        stringResource(R.string.models_opt_threads),
        opt.threads,
        threadOptions(stringResource(R.string.models_opt_threads_auto)),
    ) { threads -> onUpdateSettings { updateNemotronOptions(this, threads = threads) } }
}

@Composable
private fun LocalLlmSubSettings(
    model: ModelInfo,
    settings: Settings,
    onUpdateSettings: (Settings.() -> Settings) -> Unit,
) {
    val opt = settings.modelOptions.llm
    val isGguf = isLlamaModelId(model.id)
    val supportsNoThink = llamaModelSpec(model.id)?.supportsDisableThinking == true
    val ctx = opt.contextSize.let {
        when {
            it == 0u -> 4_096u
            it < 1_024u -> 1_024u
            it > 8_192u -> 8_192u
            else -> it
        }
    }
    val effectiveCtx = LLM_CONTEXT_SIZES.minByOrNull { kotlin.math.abs(it.toInt() - ctx.toInt()) } ?: 4_096u

    ChoiceLine(
        stringResource(R.string.models_opt_threads),
        opt.threads,
        threadOptions(stringResource(R.string.models_opt_threads_auto)),
    ) { threads -> onUpdateSettings { updateLocalLlmOptions(this, threads = threads) } }
    SwitchLine(
        stringResource(R.string.models_opt_disable_thinking),
        stringResource(
            if (supportsNoThink) R.string.models_opt_disable_thinking_hint else R.string.models_opt_disable_thinking_na,
        ),
        opt.disableThinking,
    ) { checked -> onUpdateSettings { updateLocalLlmOptions(this, disableThinking = checked) } }
    SwitchLine(
        stringResource(R.string.models_opt_use_gpu),
        stringResource(
            if (isGguf) R.string.models_opt_use_gpu_gguf_hint else R.string.models_opt_use_gpu_litert_hint,
        ),
        opt.useGpu,
    ) { checked -> onUpdateSettings { updateLocalLlmOptions(this, useGpu = checked) } }
    ChoiceLine(
        stringResource(R.string.models_opt_context_size),
        effectiveCtx,
        LLM_CONTEXT_SIZES.map { size -> size to stringResource(R.string.models_opt_context_size_value, size.toInt()) },
    ) { size -> onUpdateSettings { updateLocalLlmOptions(this, contextSize = size) } }
    Hint(
        stringResource(R.string.models_opt_context_size_hint),
        Modifier.padding(horizontal = Space.l, vertical = Space.xs),
    )
}

@Composable
private fun DiarizationSettingsSection(
    settings: Settings,
    onUpdateSettings: (Settings.() -> Settings) -> Unit,
) {
    val normalizedEmb = normalizeDiarizationEmbedding(settings.diarizationEmbeddingModel)
    val effectiveThreshold = DIARIZATION_THRESHOLDS.minByOrNull { kotlin.math.abs(it - settings.diarizationThreshold) } ?: 0.5f
    val autoSpeakersLabel = stringResource(R.string.models_diarization_max_speakers_auto)
    val maxSpeakerOptions = DIARIZATION_MAX_SPEAKERS.map { count ->
        count.toUByte() to if (count == 0) {
            autoSpeakersLabel
        } else {
            stringResource(R.string.models_diarization_max_speakers_count, count)
        }
    }
    Section(R.string.models_diarization_settings_title) {
        SwitchLine(
            stringResource(R.string.models_diarization_enable),
            stringResource(R.string.models_diarization_enable_hint),
            settings.diarizationEnabled,
        ) { checked -> onUpdateSettings { updateDiarizationSettings(this, enabled = checked) } }
        ChoiceLine(
            stringResource(R.string.models_diarization_embedding),
            normalizedEmb,
            listOf(
                "campplus" to stringResource(R.string.models_diarization_emb_campplus),
                "titanet" to stringResource(R.string.models_diarization_emb_titanet),
            ),
        ) { emb -> onUpdateSettings { updateDiarizationSettings(this, embeddingModel = emb) } }
        Column(Modifier.fillMaxWidth()) {
            ChoiceLine(
                stringResource(R.string.models_diarization_threshold),
                effectiveThreshold,
                DIARIZATION_THRESHOLDS.map { value -> value to "%.1f".format(value) },
            ) { value -> onUpdateSettings { updateDiarizationSettings(this, threshold = value) } }
            Hint(
                stringResource(R.string.models_diarization_threshold_hint),
                Modifier.padding(start = Space.l, end = Space.l, bottom = Space.s),
            )
        }
        ChoiceLine(
            stringResource(R.string.models_diarization_max_speakers),
            settings.diarizationMaxSpeakers,
            maxSpeakerOptions,
        ) { count -> onUpdateSettings { updateDiarizationSettings(this, maxSpeakers = count) } }
        Column(Modifier.fillMaxWidth()) {
            ChoiceLine(
                stringResource(R.string.models_opt_threads),
                settings.diarizationThreads,
                THREAD_VALUES.map { count ->
                    count.toUByte() to if (count == 0) {
                        stringResource(R.string.models_opt_threads_default, 2)
                    } else {
                        count.toString()
                    }
                },
            ) { threads -> onUpdateSettings { updateDiarizationSettings(this, threads = threads) } }
            Hint(
                stringResource(R.string.models_diarization_threads_hint),
                Modifier.padding(start = Space.l, end = Space.l, bottom = Space.s),
            )
        }
    }
}

@Composable
private fun DiarizationModelCard(
    model: ModelInfo,
    state: ModelState,
    selectedEmbedding: Boolean?,
    onSelectEmbedding: (() -> Unit)?,
    onDownload: () -> Unit,
    onDelete: () -> Unit,
) {
    val manager = LocalUi.current.services.models
    val resources = LocalResources.current
    val roleRes = when (model.id) {
        DIARIZATION_PYANNOTE_ID -> R.string.models_diarization_role_seg
        DIARIZATION_CAMPPLUS_ID -> R.string.models_diarization_role_campplus
        DIARIZATION_TITANET_ID -> R.string.models_diarization_role_titanet
        else -> null
    }
    AppCard {
        Column(Modifier.padding(Space.l), Arrangement.spacedBy(Space.s)) {
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(model.name, Modifier.weight(1f), style = MaterialTheme.typography.titleMedium)
                if (model.recommended && model.id != DIARIZATION_PYANNOTE_ID) RecommendedBadge()
            }
            Hint(
                listOfNotNull(
                    stringResource(R.string.models_download_size, resources.memoryAmount(model.downloadBytes)),
                    if (model.memoryBytes > 0L) llmMemoryHint(resources, model) else null,
                ).joinToString(" · "),
            )
            roleRes?.let { Hint(stringResource(it)) }
            if (selectedEmbedding == true) {
                val missing = state != ModelState.Ready
                Hint(
                    stringResource(
                        if (missing) {
                            R.string.models_diarization_selected_embedding_missing
                        } else {
                            R.string.models_diarization_selected_embedding
                        },
                    ),
                    color = if (missing) MaterialTheme.colorScheme.warn else MaterialTheme.colorScheme.ok,
                )
            } else if (model.id == DIARIZATION_PYANNOTE_ID) {
                Hint(
                    stringResource(R.string.models_diarization_required_seg),
                    color = if (state == ModelState.Ready) MaterialTheme.colorScheme.ok else MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            ModelStateControls(
                model = model,
                state = state,
                manager = manager,
                onDownload = onDownload,
                onDelete = onDelete,
                extraAction = if (selectedEmbedding == false && onSelectEmbedding != null) {
                    { SideButton(R.string.models_diarization_use_embedding, onClick = onSelectEmbedding) }
                } else {
                    null
                },
            )
        }
    }
}

@Composable
private fun ModelStateControls(
    model: ModelInfo,
    state: ModelState,
    manager: org.libreomi.app.inference.ModelManager,
    onDownload: () -> Unit,
    onDelete: () -> Unit,
    extraAction: (@Composable () -> Unit)? = null,
) {
    val resources = LocalResources.current
    when (state) {
        is ModelState.Downloading -> {
            if (state.total > 0) {
                val done = state.received.toFloat() / state.total
                LinearProgressIndicator({ done }, Modifier.fillMaxWidth())
                Hint(
                    stringResource(
                        R.string.models_progress,
                        resources.megabytes(state.received),
                        resources.megabytes(state.total),
                        (done * 100).toInt(),
                    ),
                )
            } else {
                LinearProgressIndicator(Modifier.fillMaxWidth())
                Hint(resources.megabytes(state.received))
            }
        }
        ModelState.Installing -> {
            LinearProgressIndicator(Modifier.fillMaxWidth())
            Hint(stringResource(R.string.models_installing))
        }
        is ModelState.Failed -> Hint(stringResource(state.reason.text()), color = MaterialTheme.colorScheme.error)
        ModelState.Missing, ModelState.Ready -> Unit
    }
    if (state == ModelState.Installing && extraAction == null) return
    FlowRow(
        horizontalArrangement = Arrangement.spacedBy(Space.s),
        verticalArrangement = Arrangement.spacedBy(Space.xs),
        itemVerticalAlignment = Alignment.CenterVertically,
    ) {
        when (state) {
            ModelState.Missing -> MainButton(R.string.models_download, onClick = onDownload)
            is ModelState.Downloading -> SideButton(R.string.common_cancel) { manager.cancel(model.id) }
            ModelState.Installing -> Unit
            ModelState.Ready -> {
                Hint(
                    stringResource(R.string.models_ready),
                    Modifier.padding(vertical = Space.s),
                    MaterialTheme.colorScheme.ok,
                )
                TextAction(R.string.common_delete, danger = true, onClick = onDelete)
            }
            is ModelState.Failed -> MainButton(R.string.common_retry, onClick = onDownload)
        }
        extraAction?.invoke()
    }
}
