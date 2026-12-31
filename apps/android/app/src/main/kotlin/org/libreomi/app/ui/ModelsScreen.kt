package org.libreomi.app.ui

import android.net.ConnectivityManager
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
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
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import org.libreomi.app.R
import org.libreomi.app.inference.ModelInfo
import org.libreomi.app.inference.ModelKind
import org.libreomi.app.inference.ModelState
import org.libreomi.app.inference.NEMOTRON_MODEL_ID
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

@Composable
fun ModelsScreen() {
    val ui = LocalUi.current
    val manager = ui.services.models
    val settings by ui.data.settings.collectAsStateWithLifecycle()
    val states by manager.states.collectAsStateWithLifecycle()
    val orphans by manager.orphans.collectAsStateWithLifecycle()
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

    val selectedSttId = effectiveOnDeviceSttId(manager.models, settings.onDeviceSttModel)
    fun selectStt(id: String) = ui.act.run { ui.data.updateSettings { copy(onDeviceSttModel = id) } }
    val tinyAsrState = remember(settings.speechLanguage, states) {
        tinyAsrStatus(settings.speechLanguage, states)
    }

    CardScreen(stringResource(R.string.models_title)) {
        Hint(stringResource(R.string.models_about))

        val sttModels = manager.models.filter { it.kind == ModelKind.STT }
        if (hasTinyAsr || sttModels.isNotEmpty()) {
            Heading(R.string.models_stt)
            if (hasTinyAsr) {
                TinyAsrOverviewCard(
                    status = tinyAsrState,
                    packCount = readyTinyAsrPackCount(states),
                    selected = isTinyAsrModelId(selectedSttId),
                    onSelect = { selectStt(TINYASR_MODEL_ID) },
                )
                if (tinyAsrState == TinyAsrStatus.MISSING_LID) {
                    NoticeCard(
                        R.drawable.ic_triangle_exclamation_point,
                        stringResource(R.string.models_tinyasr_lid_notice),
                    )
                }
                val allLangPacks = remember(manager.tinyAsrPacks) {
                    TINYASR_LANGUAGE_PACK_IDS.values.mapNotNull { id ->
                        manager.tinyAsrPacks.find { it.id == id }
                    }
                }
                val topPacks = remember(allLangPacks, states) {
                    allLangPacks.filter { pack ->
                        pack.id in TINYASR_PRIMARY_PACK_IDS || isPackActive(states[pack.id])
                    }
                }
                val extraPacks = remember(allLangPacks, topPacks) {
                    val topIds = topPacks.mapTo(hashSetOf()) { it.id }
                    allLangPacks.filter { it.id !in topIds }
                }
                if (topPacks.isNotEmpty()) {
                    Section(R.string.models_tinyasr_packs) {
                        for (pack in topPacks) {
                            PackRow(
                                model = pack,
                                state = states[pack.id] ?: ModelState.Missing,
                                onDownload = { downloading = pack.id },
                                onDelete = { deleting = pack.id },
                            )
                        }
                    }
                }
                if (extraPacks.isNotEmpty()) {
                    val searching = packQuery.isNotBlank()
                    val filteredExtras = remember(extraPacks, packQuery) {
                        extraPacks.filter { tinyAsrPackMatchesQuery(it.id, packQuery) }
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
                    val expanded = moreExpanded || searching
                    AppCard {
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .clickable { moreExpanded = !moreExpanded }
                                .padding(horizontal = Space.l, vertical = Space.m),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                stringResource(R.string.models_tinyasr_more_packs, if (searching) filteredExtras.size else extraPacks.size),
                                style = MaterialTheme.typography.titleSmall,
                                color = MaterialTheme.colorScheme.primary,
                            )
                            AppIcon(
                                R.drawable.ic_chevron_right,
                                null,
                                Modifier.rotate(if (expanded) 90f else 0f),
                            )
                        }
                        if (expanded) {
                            if (filteredExtras.isEmpty()) {
                                Hint(
                                    stringResource(R.string.models_tinyasr_search_empty, packQuery.trim()),
                                    Modifier.padding(start = Space.l, end = Space.l, bottom = Space.l),
                                )
                            } else {
                                for (pack in filteredExtras) {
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
                val auxPacks = manager.tinyAsrPacks.filter { it.id in TINYASR_AUX_IDS }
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
            CohereNanoPendingCard()
            for (model in sttModels) {
                ModelCard(
                    model = model,
                    state = states[model.id] ?: ModelState.Missing,
                    selected = if (hasTinyAsr) selectedSttId == model.id else null,
                    onSelect = if (hasTinyAsr) ({ selectStt(model.id) }) else null,
                    onDownload = { downloading = model.id },
                    onDelete = { deleting = model.id },
                )
            }
        }

        val llmModels = manager.models.filter { it.kind == ModelKind.LLM }
        if (llmModels.isNotEmpty()) {
            Heading(R.string.models_llm)
            for (model in llmModels) {
                ModelCard(
                    model = model,
                    state = states[model.id] ?: ModelState.Missing,
                    selected = null,
                    onSelect = null,
                    onDownload = { downloading = model.id },
                    onDelete = { deleting = model.id },
                )
            }
        }

        if (orphans.isNotEmpty()) {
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
            Text(stringResource(R.string.models_tinyasr_name), style = MaterialTheme.typography.titleMedium)
            Hint(stringResource(R.string.models_tinyasr_badge))
            Hint(stringResource(R.string.models_tinyasr_specs))
            Hint(statusText, color = statusColor)
            if (selected) {
                Hint(stringResource(R.string.models_selected_for_stt), color = MaterialTheme.colorScheme.ok)
            } else {
                SideButton(R.string.models_use_for_stt, onClick = onSelect)
            }
        }
    }
}

/** OP-52(`sherpa-onnx` 버전 승인) 전에는 가짜 내려받기·선택 버튼을 두지 않는다. */
@Composable
private fun CohereNanoPendingCard() {
    AppCard {
        Column(Modifier.padding(Space.l), Arrangement.spacedBy(Space.s)) {
            Text(stringResource(R.string.models_cohere_nano_name), style = MaterialTheme.typography.titleMedium)
            Hint(stringResource(R.string.models_cohere_nano_badge))
            Hint(stringResource(R.string.models_cohere_nano_specs))
            Hint(stringResource(R.string.models_cohere_nano_pending))
        }
    }
}

private fun isPackActive(state: ModelState?): Boolean = when (state) {
    ModelState.Ready, ModelState.Installing, is ModelState.Downloading -> true
    else -> false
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
    val isLegacyNemotron = model.id == NEMOTRON_MODEL_ID
    AppCard {
        Column(Modifier.padding(Space.l), Arrangement.spacedBy(Space.s)) {
            Text(model.name, style = MaterialTheme.typography.titleMedium)
            Hint(
                if (isLegacyNemotron) {
                    stringResource(R.string.models_nemotron_badge)
                } else {
                    listOfNotNull(
                        if (model.recommended) stringResource(R.string.models_recommended) else null,
                        stringResource(R.string.models_download_size, resources.megabytes(model.downloadBytes)),
                    ).joinToString(" · ")
                },
            )
            if (isLegacyNemotron) {
                Hint(stringResource(R.string.models_nemotron_specs))
                Hint(stringResource(R.string.models_nemotron_legacy_note))
            }
            if (selected == true) {
                Hint(stringResource(R.string.models_selected_for_stt), color = MaterialTheme.colorScheme.ok)
            } else if (selected == false && onSelect != null) {
                SideButton(R.string.models_use_for_stt, onClick = onSelect)
            }
            ModelStateControls(model, state, manager, onDownload, onDelete)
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
) {
    val resources = LocalResources.current
    when (state) {
        ModelState.Missing -> MainButton(R.string.models_download, onClick = onDownload)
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
            SideButton(R.string.common_cancel) { manager.cancel(model.id) }
        }
        ModelState.Installing -> {
            LinearProgressIndicator(Modifier.fillMaxWidth())
            Hint(stringResource(R.string.models_installing))
        }
        ModelState.Ready -> FlowRow(horizontalArrangement = Arrangement.spacedBy(Space.s)) {
            Hint(stringResource(R.string.models_ready), Modifier.padding(vertical = Space.m), MaterialTheme.colorScheme.ok)
            TextAction(R.string.common_delete, danger = true, onClick = onDelete)
        }
        is ModelState.Failed -> {
            Hint(stringResource(state.reason.text()), color = MaterialTheme.colorScheme.error)
            MainButton(R.string.common_retry, onClick = onDownload)
        }
    }
}
