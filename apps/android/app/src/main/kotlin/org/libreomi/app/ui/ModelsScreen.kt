package org.libreomi.app.ui

import android.content.res.Resources
import android.net.ConnectivityManager
import androidx.annotation.StringRes
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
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
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import org.libreomi.app.R
import org.libreomi.app.inference.COHERE_NANO_MODEL_ID
import org.libreomi.app.inference.ModelInfo
import org.libreomi.app.inference.ModelKind
import org.libreomi.app.inference.ModelState
import org.libreomi.app.inference.NEMOTRON_MODEL_ID
import org.libreomi.app.inference.SENSE_VOICE_MODEL_ID
import org.libreomi.app.inference.TINYASR_AUX_IDS
import org.libreomi.app.inference.TINYASR_LANGUAGE_PACK_IDS
import org.libreomi.app.inference.TINYASR_MODEL_ID
import org.libreomi.app.inference.TINYASR_PRIMARY_PACK_IDS
import org.libreomi.app.inference.TinyAsrStatus
import org.libreomi.app.inference.isTinyAsrModelId
import org.libreomi.app.inference.requiredTinyAsrExtras
import org.libreomi.app.inference.tinyAsrPackLabel
import org.libreomi.app.inference.tinyAsrPackMatchesQuery
import org.libreomi.app.inference.tinyAsrStatus

/** 모델 목록 상단 필터. */
enum class ModelFilter(val routeArg: String, @param:StringRes val labelRes: Int) {
    ALL("all", R.string.models_filter_all),
    STT("stt", R.string.models_filter_stt),
    LLM("llm", R.string.models_filter_llm),
    ;

    companion object {
        fun fromRouteArg(arg: String?): ModelFilter =
            entries.find { it.routeArg.equals(arg?.trim(), ignoreCase = true) } ?: ALL
    }
}

/** 상단 한 줄 요약에 들어갈 STT/LLM 설치·권장 상태. */
data class ModelOverviewSummary(
    val sttName: String?,
    val sttReady: Boolean,
    val sttPackCount: Int,
    val llmName: String?,
    val llmReady: Boolean,
    val llmRecommended: Boolean,
)

/** 플랫폼 STT 모델 표시 순서(Cohere Nano → SenseVoice → 기존 호환 Nemotron). */
private fun sttDisplayRank(id: String): Int = when (id) {
    COHERE_NANO_MODEL_ID -> 0
    SENSE_VOICE_MODEL_ID -> 1
    NEMOTRON_MODEL_ID -> 3
    else -> 2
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
    ModelFilter.LLM -> models.filter { it.kind == ModelKind.LLM }.sortedByDescending { it.recommended }
}

/** 권장 요약 LLM(없으면 첫 LLM). `전체` 화면 상단 바로가기 카드에 쓴다. */
fun featuredLlmModel(models: List<ModelInfo>): ModelInfo? =
    models.chosen(ModelKind.LLM, "")

/** 현재 `onDeviceLlmModel` 설정이 가리키는 실효 LLM ID. */
fun effectiveOnDeviceLlmId(models: List<ModelInfo>, id: String): String =
    models.chosen(ModelKind.LLM, id)?.id ?: id

/** 모델 화면 상단 요약 데이터. 전사 기본 권장값은 `TinyASR`을 유지한다(OQ-8). */
fun buildModelOverviewSummary(
    models: List<ModelInfo>,
    states: Map<String, ModelState>,
    hasTinyAsr: Boolean,
    speechLanguage: String,
    selectedSttId: String,
    selectedLlmId: String,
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
    return ModelOverviewSummary(
        sttName = sttName,
        sttReady = sttReady,
        sttPackCount = if (hasTinyAsr && (isTinyAsrModelId(selectedSttId) || sttModel == null)) packCount else 0,
        llmName = llmTarget?.name,
        llmReady = llmTarget != null && states[llmTarget.id] == ModelState.Ready,
        llmRecommended = llmTarget?.recommended == true,
    )
}

/** 1GB 이상이면 소수 1자리 GB, 미만이면 MB로 표시한다. */
fun Resources.memoryAmount(bytes: Long): String = if (bytes >= 1_000_000_000L) {
    getString(R.string.size_gb, bytes / 1_000_000_000.0)
} else {
    megabytes(bytes)
}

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
    val allDownloadable = remember(manager.models, manager.tinyAsrPacks) {
        manager.models + manager.tinyAsrPacks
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
    fun selectStt(id: String) = ui.act.run { ui.data.updateSettings { copy(onDeviceSttModel = id) } }
    fun selectLlm(id: String) = ui.act.run { ui.data.updateSettings { copy(onDeviceLlmModel = id) } }
    val tinyAsrState = remember(settings.speechLanguage, states) {
        tinyAsrStatus(settings.speechLanguage, states)
    }
    val sttModels = remember(manager.models) { filterPlatformModels(manager.models, ModelFilter.STT) }
    val llmModels = remember(manager.models) { filterPlatformModels(manager.models, ModelFilter.LLM) }
    val featuredLlm = remember(manager.models) { featuredLlmModel(manager.models) }
    val overview = remember(manager.models, states, hasTinyAsr, settings.speechLanguage, selectedSttId, selectedLlmId) {
        buildModelOverviewSummary(manager.models, states, hasTinyAsr, settings.speechLanguage, selectedSttId, selectedLlmId)
    }

    CardScreen(stringResource(R.string.models_title)) {
        ModelFilterBar(filter) { filter = it }
        ModelOverviewLine(overview)
        Hint(stringResource(R.string.models_about))

        // 긴 TinyASR 언어팩 목록을 내리지 않아도 로컬 요약 모델(Gemma 4)을 첫 화면에서 바로 찾게 한다.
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

        if (filter == ModelFilter.LLM) {
            if (llmModels.isEmpty()) {
                Placeholder(
                    R.drawable.ic_box,
                    stringResource(R.string.models_none),
                    stringResource(R.string.models_none_hint),
                )
            } else {
                Heading(R.string.models_llm)
                for (model in llmModels) {
                    ModelCard(
                        model = model,
                        state = states[model.id] ?: ModelState.Missing,
                        selected = selectedLlmId == model.id,
                        onSelect = { selectLlm(model.id) },
                        onDownload = { downloading = model.id },
                        onDelete = { deleting = model.id },
                    )
                }
            }
        }

        if (filter != ModelFilter.LLM && (hasTinyAsr || sttModels.isNotEmpty())) {
            Heading(R.string.models_stt)
            // 4개 STT 선택 카드(TinyASR · Cohere Nano · SenseVoice · Nemotron)를 최상단에 모아 바로 비교·선택하게 한다.
            if (hasTinyAsr) {
                TinyAsrOverviewCard(
                    status = tinyAsrState,
                    packCount = readyPackCount,
                    selected = isTinyAsrModelId(selectedSttId),
                    onSelect = { selectStt(TINYASR_MODEL_ID) },
                )
            }
            for (model in sttModels) {
                ModelCard(
                    model = model,
                    state = states[model.id] ?: ModelState.Missing,
                    selected = selectedSttId == model.id,
                    onSelect = { selectStt(model.id) },
                    onDownload = { downloading = model.id },
                    onDelete = { deleting = model.id },
                )
            }
            if (hasTinyAsr) {
                if (tinyAsrState == TinyAsrStatus.MISSING_LID) {
                    NoticeCard(
                        R.drawable.ic_triangle_exclamation_point,
                        stringResource(R.string.models_tinyasr_lid_notice),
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
                if (allLangPacks.isNotEmpty() || auxPacks.isNotEmpty()) {
                    TinyAsrPacksToggleCard(
                        packCount = readyPackCount,
                        expanded = tinyAsrExpanded,
                        onToggle = { tinyAsrExpanded = !tinyAsrExpanded },
                    )
                }
                if (tinyAsrExpanded) {
                    if (allLangPacks.isNotEmpty()) {
                        val searching = packQuery.isNotBlank()
                        val filteredPacks = remember(allLangPacks, packQuery) {
                            if (searching) {
                                allLangPacks.filter { tinyAsrPackMatchesQuery(it.id, packQuery) }
                            } else {
                                allLangPacks
                            }
                        }
                        OutlinedTextField(
                            value = packQuery,
                            onValueChange = { packQuery = it },
                            modifier = Modifier.fillMaxWidth(),
                            label = { Text(stringResource(R.string.models_tinyasr_search_hint)) },
                            leadingIcon = { AppIcon(R.drawable.ic_search, null) },
                            trailingIcon = if (searching) {
                                { IconAction(R.drawable.ic_x, R.string.history_search_close) { packQuery = "" } }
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
                        Section(R.string.models_tinyasr_packs) {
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
                                        onDownload = { downloading = pack.id },
                                        onDelete = { deleting = pack.id },
                                    )
                                }
                                if (!searching && filteredPacks.size > shownPacks.size) {
                                    Row(
                                        Modifier
                                            .fillMaxWidth()
                                            .clickable { moreExpanded = true }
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
                    }
                    if (auxPacks.isNotEmpty()) {
                        Section(R.string.models_tinyasr_aux) {
                            for (pack in auxPacks) {
                                PackRow(
                                    model = pack,
                                    state = states[pack.id] ?: ModelState.Missing,
                                    onDownload = { downloading = pack.id },
                                    onDelete = { deleting = pack.id },
                                )
                            }
                        }
                    }
                }
            }
        }

        if (filter == ModelFilter.ALL && llmModels.isNotEmpty()) {
            Heading(R.string.models_llm)
            for (model in llmModels) {
                ModelCard(
                    model = model,
                    state = states[model.id] ?: ModelState.Missing,
                    selected = selectedLlmId == model.id,
                    onSelect = { selectLlm(model.id) },
                    onDownload = { downloading = model.id },
                    onDelete = { deleting = model.id },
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
        val extraIds = remember(model.id, states, settings.speechLanguage) {
            requiredTinyAsrExtras(model.id, states, settings.speechLanguage)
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
private fun ModelOverviewLine(overview: ModelOverviewSummary) {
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
    Hint(stringResource(R.string.models_summary_line, sttText, llmText))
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
private fun TinyAsrOverviewCard(
    status: TinyAsrStatus,
    packCount: Int,
    selected: Boolean,
    onSelect: () -> Unit,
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
            if (selected) {
                val ready = status == TinyAsrStatus.READY
                Hint(
                    stringResource(if (ready) R.string.models_selected_for_stt else R.string.models_selected_for_stt_missing),
                    color = if (ready) MaterialTheme.colorScheme.ok else MaterialTheme.colorScheme.warn,
                )
            } else {
                SideButton(R.string.models_use_for_stt, onClick = onSelect)
            }
        }
    }
}

@Composable
private fun TinyAsrPacksToggleCard(
    packCount: Int,
    expanded: Boolean,
    onToggle: () -> Unit,
) {
    val subtitle = when {
        expanded -> stringResource(R.string.server_hide_details)
        packCount > 0 -> stringResource(R.string.models_tinyasr_packs_collapsed_count, packCount)
        else -> stringResource(R.string.models_tinyasr_packs_collapsed_hint)
    }
    AppCard {
        Line(
            title = stringResource(R.string.models_tinyasr_packs_toggle),
            subtitle = subtitle,
            onClick = onToggle,
            trailing = {
                AppIcon(
                    R.drawable.ic_chevron_right,
                    null,
                    Modifier.rotate(if (expanded) 90f else 0f),
                )
            },
        )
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
    Column(Modifier.fillMaxWidth().padding(Space.l), Arrangement.spacedBy(Space.s)) {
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
    onSelect: (() -> Unit)?,
    onDownload: () -> Unit,
    onDelete: () -> Unit,
) {
    val manager = LocalUi.current.services.models
    val resources = LocalResources.current
    val isCohere = model.id == COHERE_NANO_MODEL_ID
    val isSenseVoice = model.id == SENSE_VOICE_MODEL_ID
    val isLegacyNemotron = model.id == NEMOTRON_MODEL_ID
    val isLlm = model.kind == ModelKind.LLM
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
                Text(model.name, Modifier.weight(1f), style = MaterialTheme.typography.titleMedium)
                if (model.recommended && !isLegacyNemotron) RecommendedBadge()
            }
            Hint(
                when {
                    isCohere -> stringResource(R.string.models_cohere_nano_badge)
                    isSenseVoice -> stringResource(R.string.models_sense_voice_badge)
                    isLegacyNemotron -> stringResource(R.string.models_nemotron_badge)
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
                isLegacyNemotron -> {
                    Hint(stringResource(R.string.models_nemotron_specs))
                    Hint(stringResource(R.string.models_nemotron_legacy_note))
                }
            }
            if (isLlm) {
                Hint(stringResource(R.string.models_llm_purpose))
                when (model.id) {
                    "gemma-4-e2b" -> Hint(stringResource(R.string.models_gemma_e2b_note))
                    "gemma-4-e4b" -> Hint(stringResource(R.string.models_gemma_e4b_note))
                }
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
                    { SideButton(useLabel, onClick = onSelect) }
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
