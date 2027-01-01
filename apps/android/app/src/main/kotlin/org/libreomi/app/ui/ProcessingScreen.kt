package org.libreomi.app.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.TextObfuscationMode
import androidx.compose.foundation.text.input.clearText
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedSecureTextField
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardType
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.launch
import org.libreomi.app.R
import org.libreomi.app.inference.COHERE_NANO_MODEL_ID
import org.libreomi.app.inference.ModelKind
import org.libreomi.app.inference.ModelState
import org.libreomi.app.inference.NEMOTRON_MODEL_ID
import org.libreomi.app.inference.QWEN3_ASR_06B_MODEL_ID
import org.libreomi.app.inference.SENSE_VOICE_MODEL_ID
import org.libreomi.app.inference.TINYASR_MODEL_ID
import org.libreomi.app.inference.TinyAsrStatus
import org.libreomi.app.inference.WHISPER_SMALL_MODEL_ID
import org.libreomi.app.inference.WHISPER_TURBO_MODEL_ID
import org.libreomi.app.inference.isLlamaModelId
import org.libreomi.app.inference.isTinyAsrModelId
import org.libreomi.app.inference.resolveCohereLanguage
import org.libreomi.app.inference.tinyAsrStatus
import uniffi.weft.AudioRetention
import uniffi.weft.Backend
import uniffi.weft.Core
import uniffi.weft.CoreException
import uniffi.weft.EgressPolicy
import uniffi.weft.SecretKey
import uniffi.weft.Settings
import uniffi.weft.normalizeDiarizationEmbedding

@Composable
fun ProcessingScreen() {
    val ui = LocalUi.current
    val settings by ui.data.settings.collectAsStateWithLifecycle()
    val modelStates by ui.services.models.states.collectAsStateWithLifecycle()
    val gaps = rememberGaps()
    fun save(change: Settings.() -> Settings) = ui.act.run { ui.data.updateSettings(change) }
    val stages = listOf(settings.stt, settings.llm)
    val policy = settings.egressPolicy

    CardScreen(stringResource(R.string.processing_title)) {
        EgressPolicySection(settings, ::save)
        Section(R.string.processing_preset) {
            for (preset in Preset.entries) {
                val lockReason = listOfNotNull(
                    policy.backendLockReason(preset.stt),
                    policy.backendLockReason(preset.llm),
                ).distinct().firstOrNull()
                val subtitle = if (lockReason != null) {
                    stringResource(lockReason)
                } else {
                    stringResource(preset.hint)
                }
                RadioLine(
                    stringResource(preset.label),
                    subtitle,
                    stages == listOf(preset.stt, preset.llm),
                    enabled = lockReason == null,
                ) {
                    save {
                        copy(
                            stt = preset.stt,
                            llm = preset.llm,
                            sttFallbacks = cleanFallbacks(preset.stt, sttFallbacks),
                            llmFallbacks = cleanFallbacks(preset.llm, llmFallbacks),
                        )
                    }
                }
            }
        }
        for (gap in gaps) {
            val target = gap.targetRoute()
            NoticeCard(
                R.drawable.ic_triangle_exclamation_point,
                gap.displayText(settings, ui.services.models.models, modelStates),
                actions = if (target == Routes.PROCESSING) {
                    null
                } else {
                    { TextAction(gap.actionLabel()) { ui.go(target) } }
                },
            )
        }
        Section(R.string.processing_stages) {
            BackendChoiceLine(
                title = stringResource(R.string.processing_stt),
                value = settings.stt,
                choices = sttBackendChoices(),
                policy = policy,
            ) { next ->
                save { copy(stt = next, sttFallbacks = cleanFallbacks(next, sttFallbacks)) }
            }
            BackendChoiceLine(
                title = stringResource(R.string.processing_llm),
                value = settings.llm,
                choices = llmBackendChoices(),
                policy = policy,
            ) { next ->
                save { copy(llm = next, llmFallbacks = cleanFallbacks(next, llmFallbacks)) }
            }
            if (settings.llm == Backend.DISABLED) {
                Hint(
                    stringResource(R.string.egress_llm_disabled_hint),
                    Modifier.padding(horizontal = Space.l, vertical = Space.s),
                )
            }
            ChoiceLine(
                stringResource(R.string.processing_language),
                settings.speechLanguage,
                SPOKEN_LANGUAGE_CHOICES.map { (code, label) -> code to stringResource(label) },
            ) { save { copy(speechLanguage = it) } }
            Hint(
                stringResource(R.string.processing_language_hint),
                Modifier.padding(horizontal = Space.l, vertical = Space.s),
            )
        }
        FallbackSection(settings, ::save)
        if (settings.usesBackend(Backend.ON_DEVICE)) OnDeviceSection(settings, ::save)
        BackendSetupShortcuts(settings)
        AudioRetentionSection(settings, ::save)
        Section(R.string.terms_title) {
            TermsField(settings.terms) { save { copy(terms = it) } }
            val count = settings.replacements.size
            Line(
                stringResource(R.string.replacements_title),
                if (count == 0) {
                    stringResource(R.string.replacements_count_empty)
                } else {
                    stringResource(R.string.replacements_count, count)
                },
                onClick = { ui.go(Routes.REPLACEMENTS) },
            )
        }
        Hint(stringResource(R.string.processing_note))
    }
}

/** 자주 쓰는 조합. 나머지는 단계별로 고른다. 요약은 휴대폰에 무거워 맡기는 쪽을 먼저 보인다. */
private enum class Preset(val label: Int, val hint: Int, val stt: Backend, val llm: Backend) {
    PHONE_CLOUD(R.string.preset_phone_cloud, R.string.preset_phone_cloud_hint, Backend.ON_DEVICE, Backend.CLOUD),
    PHONE_SERVER(R.string.preset_phone_server, R.string.preset_phone_server_hint, Backend.ON_DEVICE, Backend.SERVER),
    SERVER_CLOUD(R.string.preset_server_cloud, R.string.preset_server_cloud_hint, Backend.SERVER, Backend.CLOUD),
    SERVER(R.string.preset_server, R.string.processing_server_hint, Backend.SERVER, Backend.SERVER),
    CLOUD(R.string.preset_cloud, R.string.preset_cloud_hint, Backend.CLOUD, Backend.CLOUD),
    PHONE(R.string.preset_phone, R.string.processing_on_device_hint, Backend.ON_DEVICE, Backend.ON_DEVICE),
}

@Composable
private fun EgressPolicySection(settings: Settings, save: (Settings.() -> Settings) -> Unit) {
    Section(R.string.egress_title) {
        for (policy in EgressPolicy.entries) {
            RadioLine(
                title = stringResource(policy.label()),
                subtitle = stringResource(policy.hint()),
                selected = settings.egressPolicy == policy,
            ) {
                save { copy(egressPolicy = policy) }
            }
        }
    }
}

@Composable
private fun AudioRetentionSection(settings: Settings, save: (Settings.() -> Settings) -> Unit) {
    val retentionOptions = listOf(
        AudioRetention.DELETE_AFTER_TRANSCRIBE to stringResource(R.string.audio_retention_delete),
        AudioRetention.KEEP1_DAY to stringResource(R.string.audio_retention_1d),
        AudioRetention.KEEP7_DAYS to stringResource(R.string.audio_retention_7d),
        AudioRetention.KEEP30_DAYS to stringResource(R.string.audio_retention_30d),
        AudioRetention.KEEP_UNTIL_DELETED to stringResource(R.string.audio_retention_keep),
    )
    Section(R.string.audio_retention_title) {
        ChoiceLine(
            stringResource(R.string.audio_retention_title),
            settings.audioRetention,
            retentionOptions,
        ) { policy ->
            save { copy(audioRetention = policy) }
        }
        Hint(
            stringResource(R.string.audio_retention_hint),
            Modifier.padding(horizontal = Space.l, vertical = Space.xs),
        )
    }
}

@Composable
private fun BackendChoiceLine(
    title: String,
    value: Backend,
    choices: List<Backend>,
    policy: EgressPolicy,
    onPick: (Backend) -> Unit,
) {
    var open by rememberSaveable(title) { mutableStateOf(false) }
    val currentLock = policy.backendLockReason(value)
    val subtitle = if (currentLock != null) {
        "${stringResource(value.label())} · ${stringResource(currentLock)}"
    } else {
        stringResource(value.label())
    }
    Line(title, subtitle, onClick = { open = true })
    if (open) {
        AlertDialog(
            onDismissRequest = { open = false },
            title = { Text(title) },
            text = {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    for (option in choices) {
                        val lockReason = policy.backendLockReason(option)
                        RadioLine(
                            title = stringResource(option.label()),
                            subtitle = lockReason?.let { stringResource(it) },
                            selected = option == value,
                            enabled = lockReason == null,
                        ) {
                            open = false
                            onPick(option)
                        }
                    }
                }
            },
            confirmButton = { TextAction(R.string.common_cancel, onClick = { open = false }) },
        )
    }
}

@Composable
private fun FallbackSection(settings: Settings, save: (Settings.() -> Settings) -> Unit) {
    val policy = settings.egressPolicy
    Section(R.string.fallback_title) {
        Column(Modifier.padding(Space.l), Arrangement.spacedBy(Space.s)) {
            Hint(stringResource(R.string.fallback_hint))
            if (policy.allowsBackend(Backend.CLOUD) && settings.hasCloudFallback()) {
                Row(horizontalArrangement = Arrangement.spacedBy(Space.s), verticalAlignment = Alignment.Top) {
                    AppIcon(R.drawable.ic_triangle_exclamation_point, null, tint = MaterialTheme.colorScheme.warn)
                    Hint(stringResource(R.string.fallback_cloud_warning), color = MaterialTheme.colorScheme.onSurface)
                }
            }
        }
        FallbackStageEditor(
            title = R.string.fallback_stt,
            primary = settings.stt,
            fallbacks = cleanFallbacks(settings.stt, settings.sttFallbacks),
            policy = policy,
        ) { next -> save { copy(sttFallbacks = cleanFallbacks(stt, next)) } }
        if (settings.llm != Backend.DISABLED) {
            FallbackStageEditor(
                title = R.string.fallback_llm,
                primary = settings.llm,
                fallbacks = cleanFallbacks(settings.llm, settings.llmFallbacks),
                policy = policy,
            ) { next -> save { copy(llmFallbacks = cleanFallbacks(llm, next)) } }
        }
    }
}

@Composable
private fun FallbackStageEditor(
    title: Int,
    primary: Backend,
    fallbacks: List<Backend>,
    policy: EgressPolicy,
    onChange: (List<Backend>) -> Unit,
) {
    var adding by rememberSaveable(title) { mutableStateOf(false) }
    val choices = availableFallbacks(primary, fallbacks)
    Column(Modifier.fillMaxWidth().padding(horizontal = Space.l, vertical = Space.s), Arrangement.spacedBy(Space.xs)) {
        Row(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f)) {
                Text(stringResource(title))
                if (fallbacks.isEmpty()) Hint(stringResource(R.string.fallback_none))
            }
            if (choices.isNotEmpty()) {
                TextAction(R.string.fallback_add) { adding = true }
            }
        }
        fallbacks.forEachIndexed { index, backend ->
            key(backend) {
                val lockReason = policy.backendLockReason(backend)
                val locked = lockReason != null
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(Modifier.weight(1f)) {
                        Text(
                            stringResource(R.string.fallback_item_title, index + 1, stringResource(backend.label())),
                            color = if (locked) {
                                MaterialTheme.colorScheme.onSurface.copy(alpha = 0.5f)
                            } else {
                                MaterialTheme.colorScheme.onSurface
                            },
                        )
                        if (locked) {
                            Hint(stringResource(lockReason))
                            Hint(stringResource(R.string.egress_fallback_locked))
                        }
                    }
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        IconAction(
                            R.drawable.ic_chevron_right,
                            R.string.fallback_move_up,
                            enabled = index > 0,
                            iconModifier = Modifier.rotate(-90f),
                        ) { onChange(fallbacks.moveFallback(backend, -1)) }
                        IconAction(
                            R.drawable.ic_chevron_right,
                            R.string.fallback_move_down,
                            enabled = index < fallbacks.lastIndex,
                            iconModifier = Modifier.rotate(90f),
                        ) { onChange(fallbacks.moveFallback(backend, 1)) }
                        IconAction(R.drawable.ic_trash, R.string.fallback_remove) {
                            onChange(fallbacks.filterNot { it == backend })
                        }
                    }
                }
            }
        }
    }
    if (adding) {
        AlertDialog(
            onDismissRequest = { adding = false },
            title = { Text(stringResource(R.string.fallback_add_title)) },
            text = {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    for (option in choices) {
                        val lockReason = policy.backendLockReason(option)
                        val subtitle = when {
                            lockReason != null -> stringResource(lockReason)
                            option == Backend.CLOUD -> stringResource(R.string.fallback_cloud_warning)
                            else -> null
                        }
                        RadioLine(
                            title = stringResource(option.label()),
                            subtitle = subtitle,
                            selected = false,
                            enabled = lockReason == null,
                        ) {
                            adding = false
                            onChange(fallbacks + option)
                        }
                    }
                }
            },
            confirmButton = { TextAction(R.string.common_cancel) { adding = false } },
        )
    }
}

@Composable
private fun OnDeviceSection(settings: Settings, save: (Settings.() -> Settings) -> Unit) {
    val ui = LocalUi.current
    val models = ui.services.models
    val states by models.states.collectAsStateWithLifecycle()

    @Composable
    fun pick(title: Int, kind: ModelKind, id: String, onPick: (String) -> Unit) {
        val options = models.models.filter { it.kind == kind }.map {
            val ready = states[it.id] == ModelState.Ready
            it.id to if (ready) it.name else stringResource(R.string.models_not_downloaded, it.name)
        }
        val chosen = models.models.chosen(kind, id)
        if (chosen != null) ChoiceLine(stringResource(title), chosen.id, options, onPick = onPick)
    }
    Section(R.string.backend_on_device) {
        if (Backend.ON_DEVICE in settings.sttCandidates()) {
            val tinyAsrState = remember(settings.speechLanguage, states) {
                tinyAsrStatus(settings.speechLanguage, states)
            }
            val tinyAsrName = stringResource(R.string.models_tinyasr_name)
            val orderedSttModels = remember(models.models) { filterPlatformModels(models.models, ModelFilter.STT) }
            val sttOptions = buildList {
                add(TINYASR_MODEL_ID to stringResource(tinyAsrState.choiceLabel(), tinyAsrName))
                for (model in orderedSttModels) {
                    val ready = states[model.id] == ModelState.Ready
                    val displayName = when (model.id) {
                        COHERE_NANO_MODEL_ID -> stringResource(R.string.models_cohere_nano_choice, model.name)
                        SENSE_VOICE_MODEL_ID -> stringResource(R.string.models_sense_voice_choice, model.name)
                        QWEN3_ASR_06B_MODEL_ID -> stringResource(R.string.models_qwen3_asr_choice, model.name)
                        WHISPER_SMALL_MODEL_ID -> stringResource(R.string.models_whisper_small_choice, model.name)
                        WHISPER_TURBO_MODEL_ID -> stringResource(R.string.models_whisper_turbo_choice, model.name)
                        NEMOTRON_MODEL_ID -> stringResource(R.string.models_nemotron_choice_legacy, model.name)
                        else -> model.name
                    }
                    val label = if (ready) displayName else stringResource(R.string.models_not_downloaded, displayName)
                    add(model.id to label)
                }
            }
            val sttDescriptions: Map<String, String> = buildMap {
                put(TINYASR_MODEL_ID, stringResource(R.string.models_tinyasr_badge))
                put(COHERE_NANO_MODEL_ID, stringResource(R.string.models_cohere_nano_badge))
                put(SENSE_VOICE_MODEL_ID, stringResource(R.string.models_sense_voice_badge))
                put(QWEN3_ASR_06B_MODEL_ID, stringResource(R.string.models_qwen3_asr_badge))
                put(WHISPER_SMALL_MODEL_ID, stringResource(R.string.models_whisper_small_badge))
                put(WHISPER_TURBO_MODEL_ID, stringResource(R.string.models_whisper_turbo_badge))
                put(NEMOTRON_MODEL_ID, stringResource(R.string.models_nemotron_badge))
            }
            val selectedStt = effectiveOnDeviceSttId(models.models, settings.onDeviceSttModel, states)
            ChoiceLine(
                stringResource(R.string.models_stt),
                selectedStt,
                sttOptions,
                optionDescriptions = sttDescriptions::get,
            ) { chosenId ->
                save { copy(onDeviceSttModel = chosenId) }
                if (!isTinyAsrModelId(chosenId) && states[chosenId] != ModelState.Ready) {
                    ui.act.show(text(R.string.models_stt_not_downloaded_snack), R.string.models_download) {
                        ui.go(Routes.models(ModelFilter.STT))
                    }
                }
            }
            val selectedSttModel = orderedSttModels.find { it.id == selectedStt }
            Column(Modifier.padding(horizontal = Space.l, vertical = Space.s), Arrangement.spacedBy(Space.xs)) {
                when {
                    isTinyAsrModelId(selectedStt) -> {
                        Hint(stringResource(R.string.models_tinyasr_specs))
                        val statusText = when (tinyAsrState) {
                            TinyAsrStatus.READY ->
                                stringResource(R.string.models_tinyasr_status_ready, readyTinyAsrPackCount(states))
                            TinyAsrStatus.MISSING_PACK -> stringResource(R.string.models_tinyasr_status_missing_pack)
                            TinyAsrStatus.MISSING_VAD -> stringResource(R.string.models_tinyasr_status_missing_vad)
                            TinyAsrStatus.MISSING_LID -> stringResource(R.string.models_tinyasr_status_missing_lid)
                            TinyAsrStatus.UNSUPPORTED_LANGUAGE ->
                                stringResource(R.string.models_tinyasr_status_unsupported_lang)
                        }
                        Hint(
                            statusText,
                            color = if (tinyAsrState == TinyAsrStatus.READY) {
                                MaterialTheme.colorScheme.ok
                            } else {
                                MaterialTheme.colorScheme.warn
                            },
                        )
                    }
                    selectedStt == COHERE_NANO_MODEL_ID -> {
                        Hint(stringResource(R.string.models_cohere_nano_specs))
                        if (settings.speechLanguage.isBlank()) {
                            val fallbackLang = resolveCohereLanguage("")
                            Hint(
                                stringResource(R.string.models_cohere_nano_auto_fallback, fallbackLang),
                                color = MaterialTheme.colorScheme.warn,
                            )
                        } else {
                            Hint(stringResource(R.string.models_cohere_nano_lang_note))
                        }
                    }
                    selectedStt == SENSE_VOICE_MODEL_ID -> {
                        Hint(stringResource(R.string.models_sense_voice_specs))
                        Hint(stringResource(R.string.models_sense_voice_note))
                    }
                    selectedStt == QWEN3_ASR_06B_MODEL_ID -> {
                        Hint(stringResource(R.string.models_qwen3_asr_specs))
                        Hint(stringResource(R.string.models_qwen3_asr_badge), color = MaterialTheme.colorScheme.warn)
                    }
                    selectedStt == WHISPER_SMALL_MODEL_ID -> {
                        Hint(stringResource(R.string.models_whisper_small_specs))
                    }
                    selectedStt == WHISPER_TURBO_MODEL_ID -> {
                        Hint(stringResource(R.string.models_whisper_turbo_specs))
                        Hint(stringResource(R.string.models_whisper_turbo_badge), color = MaterialTheme.colorScheme.warn)
                    }
                    isNemotronModelId(selectedStt) -> {
                        Hint(stringResource(R.string.models_nemotron_specs))
                        Hint(stringResource(R.string.models_nemotron_legacy_note))
                    }
                }
            }
            if (!isTinyAsrModelId(selectedStt) && selectedSttModel != null && states[selectedSttModel.id] != ModelState.Ready) {
                Line(
                    stringResource(R.string.models_open_stt_download),
                    stringResource(R.string.models_open_stt_download_hint, selectedSttModel.name),
                    icon = R.drawable.ic_download,
                    onClick = { ui.go(Routes.models(ModelFilter.STT)) },
                )
            }
            if (isTinyAsrModelId(selectedStt)) {
                Line(
                    stringResource(R.string.models_tinyasr_manage_shortcut),
                    stringResource(R.string.models_tinyasr_manage_shortcut_hint),
                    icon = R.drawable.ic_sliders_horizontal,
                    onClick = { ui.go(Routes.models(ModelFilter.STT)) },
                )
            }
            if (models.diarizationModels.isNotEmpty()) {
                val embLabel = if (normalizeDiarizationEmbedding(settings.diarizationEmbeddingModel) == "titanet") {
                    "TitaNet"
                } else {
                    "CAM++"
                }
                val diarReady = isDiarizationReady(settings.diarizationEmbeddingModel, states)
                val diarSubtitle = when {
                    !settings.diarizationEnabled -> stringResource(R.string.models_diarization_shortcut_off)
                    diarReady -> stringResource(R.string.models_diarization_shortcut_ready, embLabel)
                    else -> stringResource(R.string.models_diarization_shortcut_missing, embLabel)
                }
                Line(
                    stringResource(R.string.models_diarization_shortcut_title),
                    diarSubtitle,
                    icon = R.drawable.ic_users,
                    onClick = { ui.go(Routes.models(ModelFilter.DIARIZATION)) },
                )
            }
        }
        if (Backend.ON_DEVICE in settings.llmCandidates()) {
            val selectedLlm = models.models.chosen(ModelKind.LLM, settings.onDeviceLlmModel)
            pick(R.string.models_llm, ModelKind.LLM, settings.onDeviceLlmModel) { chosenId ->
                val ready = states[chosenId] == ModelState.Ready
                save { copy(onDeviceLlmModel = chosenId) }
                if (!ready) {
                    ui.act.show(text(R.string.models_llm_not_downloaded_snack), R.string.models_download) {
                        ui.go(Routes.models(ModelFilter.LLM))
                    }
                }
            }
            if (selectedLlm != null) {
                val runtimeHint = stringResource(
                    if (isLlamaModelId(selectedLlm.id)) R.string.models_llm_purpose_gguf else R.string.models_llm_purpose,
                )
                Hint(runtimeHint, Modifier.padding(horizontal = Space.l, vertical = Space.xs))
            }
            if (selectedLlm != null && states[selectedLlm.id] != ModelState.Ready) {
                Line(
                    stringResource(R.string.models_open_llm_download),
                    stringResource(R.string.models_open_llm_download_hint, selectedLlm.name),
                    icon = R.drawable.ic_download,
                    onClick = { ui.go(Routes.models(ModelFilter.LLM)) },
                )
            }
        }
        Line(stringResource(R.string.models_title), stringResource(R.string.models_hint), onClick = { ui.go(Routes.MODELS) })
    }
}

@Composable
private fun BackendSetupShortcuts(settings: Settings) {
    val ui = LocalUi.current
    Section(R.string.processing_backend_setup) {
        if (!settings.usesBackend(Backend.ON_DEVICE)) {
            Line(
                stringResource(R.string.models_title),
                stringResource(R.string.models_hint),
                R.drawable.ic_box,
                onClick = { ui.go(Routes.MODELS) },
            )
        }
        Line(
            stringResource(R.string.cloud_models_title),
            cloudModelsSummaryText(settings),
            R.drawable.ic_cloud,
            onClick = { ui.go(Routes.CLOUD_MODELS) },
        )
        Line(
            stringResource(R.string.servers_title),
            serversSummaryText(settings),
            R.drawable.ic_server,
            onClick = { ui.go(Routes.SERVERS) },
        )
    }
}

/** 저장한 값으로 시험하고 결과를 그 자리에 남긴다. [inputs]가 바뀌면 앞의 결과는 의미가 없으므로 지운다. */
@Composable
internal fun <T> ConnectionTest(
    enabled: Boolean,
    inputs: List<Any>,
    test: Core.() -> T,
    hint: Int? = null,
    success: @Composable (T) -> Unit,
) {
    val data = LocalUi.current.data
    val scope = rememberCoroutineScope()
    var testing by remember { mutableStateOf(false) }
    var result by remember(inputs) { mutableStateOf<Result<T>?>(null) }
    Column(Modifier.padding(Space.l), Arrangement.spacedBy(Space.s)) {
        SideButton(R.string.server_test, Modifier.fillMaxWidth(), !testing && enabled) {
            scope.launch {
                testing = true
                result = null
                result = try {
                    Result.success(data.io(test))
                } catch (e: CoreException) {
                    Result.failure(e)
                } finally {
                    testing = false
                }
            }
        }
        hint?.let { Hint(stringResource(it)) }
        if (testing) LinearProgressIndicator(Modifier.fillMaxWidth())
        result?.onSuccess { success(it) }?.onFailure {
            val problem = (it as CoreException).problem()
            NoticeCard(R.drawable.ic_triangle_exclamation_point, stringResource(problem.text), MaterialTheme.colorScheme.error, problem.detail)
        }
    }
}

// --- 입력란 -------------------------------------------------------------------

/** 저장을 눌러야 반영되는 글 설정. 글자마다 저장하면 대기 중인 작업이 반쯤 쓴 값으로 다시 시작한다. */
@Composable
fun SettingField(label: Int, saved: String, url: Boolean = false, hint: Int? = null, onSave: (String) -> Unit) {
    var draft by rememberSaveable(saved) { mutableStateOf(saved) }
    val check = if (url) checkUrl(draft) else UrlCheck.OK
    val note = when (check) {
        UrlCheck.INVALID -> R.string.url_invalid
        UrlCheck.INSECURE -> R.string.url_insecure
        else -> hint
    }
    Column(Modifier.padding(horizontal = Space.l, vertical = Space.s)) {
        OutlinedTextField(
            draft,
            { draft = it },
            Modifier.fillMaxWidth(),
            label = { Text(stringResource(label)) },
            supportingText = note?.let { { Text(stringResource(it)) } },
            isError = check == UrlCheck.INVALID,
            singleLine = true,
            keyboardOptions = KeyboardOptions(
                autoCorrectEnabled = false,
                keyboardType = if (url) KeyboardType.Uri else KeyboardType.Text,
            ),
        )
        if (draft.trim() != saved) {
            TextAction(R.string.common_save, enabled = check != UrlCheck.INVALID) { onSave(draft.trim()) }
        }
    }
}

/** 한 줄에 하나씩 적는다. 비었거나 겹치는 줄은 저장할 때 코어가 정리한다. */
@Composable
private fun TermsField(saved: List<String>, onSave: (List<String>) -> Unit) {
    val text = saved.joinToString("\n")
    var draft by rememberSaveable(text) { mutableStateOf(text) }
    Column(Modifier.padding(horizontal = Space.l, vertical = Space.s)) {
        OutlinedTextField(
            draft,
            { draft = it },
            Modifier.fillMaxWidth(),
            label = { Text(stringResource(R.string.terms_field)) },
            supportingText = { Text(stringResource(R.string.terms_hint)) },
            keyboardOptions = KeyboardOptions(autoCorrectEnabled = false),
            minLines = 3,
            maxLines = 8,
        )
        val terms = draft.lines().map { it.trim() }.filter { it.isNotEmpty() }
        if (terms != saved) TextAction(R.string.common_save) { onSave(terms) }
    }
}

/** 키와 토큰. 저장한 값은 다시 보이지 않고 있다는 것만 알린다. */
@Composable
fun SecretField(key: SecretKey, stored: Boolean, optional: Boolean = false, providerLabel: String? = null) {
    val ui = LocalUi.current
    val baseName = stringResource(if (key == SecretKey.SERVER_TOKEN) R.string.server_token else R.string.field_api_key)
    val label = if (providerLabel != null && key != SecretKey.SERVER_TOKEN) {
        stringResource(R.string.cloud_provider_key_label, providerLabel)
    } else {
        baseName
    }
    SecretInputField(
        stateKey = key,
        label = label,
        deleteTitle = stringResource(R.string.secret_delete_title, label),
        stored = stored,
        optional = optional,
        sourceHint = key.where(),
        onSave = { value -> ui.data.io { setSecret(key, value) } },
        onDelete = { ui.data.io { setSecret(key, "") } },
    )
}

@Composable
internal fun SecretInputField(
    stateKey: Any,
    label: String,
    deleteTitle: String,
    stored: Boolean,
    optional: Boolean,
    sourceHint: Int,
    onSave: suspend (String) -> Unit,
    onDelete: suspend () -> Unit,
) {
    val ui = LocalUi.current
    // 화면 회전에도 남기지 않는다. 저장 상태에 키가 평문으로 들어가면 안 된다.
    val draft = remember(stateKey) { TextFieldState() }
    var visible by remember(stateKey) { mutableStateOf(false) }
    var removing by remember(stateKey) { mutableStateOf(false) }
    val statusBadge = stringResource(if (stored) R.string.cloud_key_status_set else R.string.cloud_key_status_unset)
    Column(Modifier.padding(horizontal = Space.l, vertical = Space.s)) {
        OutlinedSecureTextField(
            draft,
            Modifier.fillMaxWidth(),
            label = { Text(label) },
            supportingText = {
                val hint = stringResource(
                    when {
                        stored -> R.string.secret_stored
                        optional -> R.string.secret_optional
                        else -> sourceHint
                    },
                )
                Text(stringResource(R.string.secret_status_line, statusBadge, hint))
            },
            textObfuscationMode = if (visible) TextObfuscationMode.Visible else TextObfuscationMode.Hidden,
            trailingIcon = {
                val icon = if (visible) R.drawable.ic_eye_off else R.drawable.ic_eye
                IconAction(icon, if (visible) R.string.secret_hide else R.string.secret_show) { visible = !visible }
            },
        )
        FlowRow {
            if (draft.text.isNotBlank()) {
                TextAction(R.string.common_save) {
                    val value = draft.text.toString()
                    ui.act.run(R.string.secret_saved) {
                        onSave(value)
                        // 실패하면 입력을 남겨 다시 저장할 수 있게 한다.
                        draft.clearText()
                        visible = false
                    }
                }
            }
            if (stored) TextAction(R.string.common_delete, danger = true) { removing = true }
        }
    }
    if (removing) {
        ConfirmDialog(
            deleteTitle,
            stringResource(R.string.secret_delete_body),
            R.string.common_delete,
            onDismiss = { removing = false },
        ) { ui.act.run(R.string.common_deleted) { onDelete() } }
    }
}

private fun SecretKey.where(): Int = when (this) {
    SecretKey.GEMINI -> R.string.secret_from_gemini
    SecretKey.DEEPGRAM -> R.string.secret_from_deepgram
    SecretKey.ANTHROPIC -> R.string.secret_from_anthropic
    SecretKey.OPEN_AI -> R.string.secret_from_openai
    SecretKey.CUSTOM_LLM -> R.string.secret_optional
    SecretKey.SERVER_TOKEN -> R.string.secret_from_server
}
