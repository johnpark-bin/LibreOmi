package org.libreomi.app.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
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
import androidx.compose.material3.TextButton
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
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.KeyboardType
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.launch
import org.libreomi.app.R
import org.libreomi.app.inference.ModelKind
import org.libreomi.app.inference.ModelState
import org.libreomi.app.inference.NEMOTRON_MODEL_ID
import org.libreomi.app.inference.TINYASR_MODEL_ID
import org.libreomi.app.inference.TinyAsrStatus
import org.libreomi.app.inference.isTinyAsrModelId
import org.libreomi.app.inference.tinyAsrStatus
import uniffi.weft.AudioRetention
import uniffi.weft.Backend
import uniffi.weft.CloudLlm
import uniffi.weft.CloudStt
import uniffi.weft.Core
import uniffi.weft.CoreException
import uniffi.weft.EgressPolicy
import uniffi.weft.ModelStatus
import uniffi.weft.SecretKey
import uniffi.weft.ServerProfile
import uniffi.weft.Settings

@Composable
fun ProcessingScreen() {
    val ui = LocalUi.current
    val settings by ui.data.settings.collectAsStateWithLifecycle()
    val secrets = rememberSecrets().valueOrNull().orEmpty()
    val servers = remember(settings) { effectiveServers(settings) }
    val serverTokens = rememberServerTokens(servers).orEmpty()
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
        for (gap in gaps) NoticeCard(R.drawable.ic_triangle_exclamation_point, stringResource(gap.text))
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
        if (settings.usesCloudStt()) {
            CloudSttSection(settings, secrets, isFallback = settings.stt != Backend.CLOUD, ::save)
        }
        if (settings.usesCloudLlm()) {
            CloudLlmSection(settings, secrets, isFallback = settings.llm != Backend.CLOUD, ::save)
        }
        if (settings.usesBackend(Backend.SERVER)) ServerSection(settings, servers, serverTokens, ::save)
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
private fun PolicyLockBanner(reason: Int) {
    Row(
        Modifier.fillMaxWidth().padding(horizontal = Space.l, vertical = Space.s),
        horizontalArrangement = Arrangement.spacedBy(Space.s),
        verticalAlignment = Alignment.Top,
    ) {
        AppIcon(R.drawable.ic_shield_check, null, tint = MaterialTheme.colorScheme.warn)
        Column(verticalArrangement = Arrangement.spacedBy(Space.hair)) {
            Hint(stringResource(reason), color = MaterialTheme.colorScheme.onSurface)
            Hint(stringResource(R.string.egress_section_locked))
        }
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
            val sttOptions = buildList {
                add(TINYASR_MODEL_ID to stringResource(tinyAsrState.choiceLabel(), tinyAsrName))
                for (model in models.models.filter { it.kind == ModelKind.STT }) {
                    val ready = states[model.id] == ModelState.Ready
                    val label = when {
                        model.id == NEMOTRON_MODEL_ID && ready ->
                            stringResource(R.string.models_nemotron_choice_legacy, model.name)
                        model.id == NEMOTRON_MODEL_ID ->
                            stringResource(
                                R.string.models_not_downloaded,
                                stringResource(R.string.models_nemotron_choice_legacy, model.name),
                            )
                        ready -> model.name
                        else -> stringResource(R.string.models_not_downloaded, model.name)
                    }
                    add(model.id to label)
                }
            }
            val selectedStt = effectiveOnDeviceSttId(models.models, settings.onDeviceSttModel)
            ChoiceLine(stringResource(R.string.models_stt), selectedStt, sttOptions) {
                save { copy(onDeviceSttModel = it) }
            }
            Column(Modifier.padding(horizontal = Space.l, vertical = Space.s), Arrangement.spacedBy(Space.xs)) {
                if (isTinyAsrModelId(selectedStt)) {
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
                } else if (selectedStt == NEMOTRON_MODEL_ID) {
                    Hint(stringResource(R.string.models_nemotron_badge))
                    Hint(stringResource(R.string.models_nemotron_specs))
                }
                Hint(stringResource(R.string.models_cohere_nano_pending))
            }
            if (isTinyAsrModelId(selectedStt)) {
                TinyAsrAdvancedSection(settings, save)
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
private fun TinyAsrAdvancedSection(
    settings: Settings,
    save: (Settings.() -> Settings) -> Unit,
) {
    var expanded by remember { mutableStateOf(false) }
    val options = listOf(
        0.toUByte() to stringResource(R.string.models_tinyasr_threads_auto),
        1.toUByte() to stringResource(R.string.models_tinyasr_threads_1),
        2.toUByte() to "2",
        4.toUByte() to "4",
        6.toUByte() to "6",
        8.toUByte() to stringResource(R.string.models_tinyasr_threads_8),
    )
    val langOptions = listOf(
        "" to stringResource(R.string.models_tinyasr_lang_auto),
        "ko" to "한국어 (ko)",
        "en" to "English (en)",
        "ja" to "日本語 (ja)",
        "zh" to "中文 (zh)",
    )
    ChoiceLine(
        stringResource(R.string.models_tinyasr_fixed_lang),
        settings.speechLanguage,
        langOptions,
    ) { lang ->
        save { copy(speechLanguage = lang) }
    }
    Hint(
        stringResource(R.string.models_tinyasr_fixed_lang_hint),
        Modifier.padding(horizontal = Space.l, vertical = Space.xs),
    )
    Line(
        stringResource(R.string.models_tinyasr_advanced),
        stringResource(
            if (expanded) R.string.server_hide_details else R.string.models_tinyasr_advanced_hint,
        ),
        onClick = { expanded = !expanded },
    )
    if (expanded) {
        ChoiceLine(
            stringResource(R.string.models_tinyasr_threads),
            settings.tinyasrThreads,
            options,
        ) { threads ->
            save { copy(tinyasrThreads = threads) }
        }
        Hint(
            stringResource(R.string.models_tinyasr_threads_hint),
            Modifier.padding(horizontal = Space.l, vertical = Space.s),
        )
    }
}

@Composable
private fun CloudSttSection(
    settings: Settings,
    secrets: Set<SecretKey>,
    isFallback: Boolean,
    save: (Settings.() -> Settings) -> Unit,
) = Section(R.string.processing_cloud_stt) {
    settings.egressPolicy.backendLockReason(Backend.CLOUD)?.let { PolicyLockBanner(it) }
    if (isFallback) Hint(stringResource(R.string.fallback_section_note), Modifier.padding(horizontal = Space.l, vertical = Space.s))
    ChoiceLine(
        stringResource(R.string.processing_provider),
        settings.cloudStt,
        listOf(CloudStt.GEMINI to "Google Gemini", CloudStt.DEEPGRAM to "Deepgram"),
    ) {
        // 모델 이름은 업체마다 다르다. 바꾸면 그 업체의 기본 모델로 돌린다.
        save { copy(cloudStt = it, cloudSttModel = "") }
    }
    val key = settings.cloudStt.secret()
    SecretField(key, key in secrets)
    SettingField(R.string.field_model, settings.cloudSttModel, hint = R.string.processing_model_default) {
        save { copy(cloudSttModel = it) }
    }
}

@Composable
private fun CloudLlmSection(
    settings: Settings,
    secrets: Set<SecretKey>,
    isFallback: Boolean,
    save: (Settings.() -> Settings) -> Unit,
) = Section(R.string.processing_cloud_llm) {
    settings.egressPolicy.backendLockReason(Backend.CLOUD)?.let { PolicyLockBanner(it) }
    if (isFallback) Hint(stringResource(R.string.fallback_section_note), Modifier.padding(horizontal = Space.l, vertical = Space.s))
    ChoiceLine(
        stringResource(R.string.processing_provider),
        settings.cloudLlm,
        listOf(
            CloudLlm.OPEN_AI to "OpenAI",
            CloudLlm.GEMINI to "Google Gemini",
            CloudLlm.ANTHROPIC to "Anthropic Claude",
            CloudLlm.CUSTOM to stringResource(R.string.processing_custom),
        ),
    ) { save { copy(cloudLlm = it, cloudLlmModel = "") } }
    if (settings.cloudLlm == CloudLlm.CUSTOM) {
        FlowRow(Modifier.padding(horizontal = Space.s)) {
            for ((name, url) in PRESETS) {
                TextButton({ save { copy(customLlmUrl = url) } }) { Text(name) }
            }
        }
        SettingField(R.string.field_address, settings.customLlmUrl, url = true, hint = R.string.processing_custom_hint) {
            save { copy(customLlmUrl = it) }
        }
        SettingField(R.string.field_model, settings.customLlmModel) { save { copy(customLlmModel = it) } }
        ModelPicker(settings, secrets) { save { copy(customLlmModel = it) } }
    } else {
        SettingField(R.string.field_model, settings.cloudLlmModel, hint = R.string.processing_model_default) {
            save { copy(cloudLlmModel = it) }
        }
    }
    val key = settings.cloudLlm.secret()
    if (settings.usesCloudStt() && settings.cloudStt.secret() == key) {
        Hint(stringResource(R.string.secret_shared), Modifier.padding(Space.l))
    } else {
        SecretField(key, key in secrets, optional = settings.cloudLlm == CloudLlm.CUSTOM)
    }
    val inputs = listOf(settings.cloudLlm, settings.cloudLlmModel, settings.customLlmUrl, settings.customLlmModel, secrets)
    ConnectionTest(cloudLlmComplete(settings, secrets), inputs, { testLlm() }, R.string.llm_test_hint) {
        NoticeCard(R.drawable.ic_circle_check, stringResource(R.string.llm_test_ok), MaterialTheme.colorScheme.ok)
    }
}

/** OpenAI 호환 서비스의 공개된 주소. */
private val PRESETS = listOf(
    "OpenRouter" to "https://openrouter.ai/api/v1",
    "Ollama" to "http://localhost:11434/v1",
)

@Composable
private fun ServerSection(
    settings: Settings,
    servers: List<ServerProfile>,
    serverTokens: Set<String>,
    save: (Settings.() -> Settings) -> Unit,
) {
    var adding by rememberSaveable { mutableStateOf(false) }
    var expandedIds by remember { mutableStateOf<Set<String>>(emptySet()) }
    val primaryActiveId = servers.firstOrNull { it.isActive() }?.id

    Section(R.string.backend_server) {
        settings.egressPolicy.backendLockReason(Backend.SERVER)?.let { PolicyLockBanner(it) }
        Column(Modifier.padding(Space.l), Arrangement.spacedBy(Space.s)) {
            Hint(stringResource(R.string.server_section_hint))
            SideButton(R.string.server_add, Modifier.fillMaxWidth()) { adding = true }
            if (servers.isEmpty()) Hint(stringResource(R.string.server_empty))
        }
        servers.forEachIndexed { index, profile ->
            key(profile.id) {
                val expanded = servers.size == 1 || profile.id in expandedIds
                ServerProfileEditor(
                    index = index,
                    total = servers.size,
                    profile = profile,
                    isPrimaryActive = profile.id == primaryActiveId,
                    hasToken = profile.id in serverTokens,
                    expanded = expanded,
                    canToggleExpand = servers.size > 1,
                    onToggleExpand = {
                        expandedIds = if (profile.id in expandedIds) expandedIds - profile.id else expandedIds + profile.id
                    },
                    onMove = { delta -> save { withServers(servers.moveServer(profile.id, delta)) } },
                    onUpdate = { change -> save { withServers(servers.updateServer(profile.id, change)) } },
                    onDelete = {
                        expandedIds = expandedIds - profile.id
                        save { withServers(servers.removeServer(profile.id)) }
                    },
                )
            }
        }
    }
    if (adding) {
        AddServerDialog(
            onDismiss = { adding = false },
            onAdd = { name, url ->
                val newProfile = ServerProfile(
                    id = newServerProfileId(servers),
                    name = name.trim(),
                    url = normalizeServerUrl(url),
                    enabled = true,
                )
                adding = false
                expandedIds = expandedIds + newProfile.id
                save { withServers(servers + newProfile) }
            },
        )
    }
}

@Composable
private fun ServerProfileEditor(
    index: Int,
    total: Int,
    profile: ServerProfile,
    isPrimaryActive: Boolean,
    hasToken: Boolean,
    expanded: Boolean,
    canToggleExpand: Boolean,
    onToggleExpand: () -> Unit,
    onMove: (Int) -> Unit,
    onUpdate: ((ServerProfile) -> ServerProfile) -> Unit,
    onDelete: () -> Unit,
) {
    val resources = LocalResources.current
    var removing by remember(profile.id) { mutableStateOf(false) }
    val display = profile.displayLabel()
    val stateText = when {
        !profile.enabled -> stringResource(R.string.server_status_disabled)
        isPrimaryActive -> stringResource(R.string.server_status_primary_live)
        else -> stringResource(R.string.server_status_enabled)
    }
    val tokenText = stringResource(if (hasToken) R.string.server_status_token_saved else R.string.server_status_no_token)
    val subtitle = buildList {
        add(stateText)
        add(tokenText)
        if (!expanded && profile.url.isNotBlank() && profile.name.isNotBlank()) add(profile.url)
    }.joinToString(" · ")

    Column(Modifier.fillMaxWidth()) {
        Row(
            Modifier.fillMaxWidth()
                .then(if (canToggleExpand) Modifier.clickable(role = Role.Button, onClick = onToggleExpand) else Modifier)
                .padding(horizontal = Space.l, vertical = Space.m),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f)) {
                Text(stringResource(R.string.server_item_title, index + 1, display), style = MaterialTheme.typography.titleMedium)
                Hint(subtitle)
            }
        }
        FlowRow(
            Modifier.fillMaxWidth().padding(horizontal = Space.s),
            horizontalArrangement = Arrangement.End,
            itemVerticalAlignment = Alignment.CenterVertically,
        ) {
            if (total > 1) {
                IconAction(
                    R.drawable.ic_chevron_right,
                    R.string.fallback_move_up,
                    enabled = index > 0,
                    iconModifier = Modifier.rotate(-90f),
                ) { onMove(-1) }
                IconAction(
                    R.drawable.ic_chevron_right,
                    R.string.fallback_move_down,
                    enabled = index < total - 1,
                    iconModifier = Modifier.rotate(90f),
                ) { onMove(1) }
            }
            if (canToggleExpand) {
                TextAction(if (expanded) R.string.server_hide_details else R.string.server_edit, onClick = onToggleExpand)
            }
            IconAction(R.drawable.ic_trash, R.string.common_delete) { removing = true }
        }
        if (expanded) {
            SwitchLine(stringResource(R.string.server_enabled), null, profile.enabled) { checked ->
                onUpdate { it.copy(enabled = checked) }
            }
            SettingField(R.string.server_name, profile.name, hint = R.string.server_name_hint) { name ->
                onUpdate { it.copy(name = name) }
            }
            SettingField(R.string.server_address, profile.url, url = true, hint = R.string.server_address_hint) { url ->
                onUpdate { it.copy(url = normalizeServerUrl(url)) }
            }
            ServerTokenField(profile.id, display, hasToken)
            ConnectionTest(
                hasToken && profile.url.isNotBlank(),
                listOf(profile.id, profile.url, hasToken),
                { testServerProfile(profile.id) },
            ) { info ->
                val overloaded = info.queue?.overloaded == true
                val lines = buildList {
                    add(stringResource(R.string.server_stt, info.stt.describe()))
                    add(stringResource(R.string.server_llm, info.llm.describe()))
                    info.queue?.let { add(queueInfoSummary(resources, it)) }
                }.joinToString("\n")
                NoticeCard(
                    if (overloaded) R.drawable.ic_triangle_exclamation_point else R.drawable.ic_circle_check,
                    stringResource(R.string.server_ok, info.name, info.version),
                    if (overloaded) MaterialTheme.colorScheme.warn else MaterialTheme.colorScheme.ok,
                    lines,
                )
            }
        }
    }
    if (removing) {
        ConfirmDialog(
            stringResource(R.string.server_delete_title, display),
            stringResource(R.string.server_delete_body),
            R.string.common_delete,
            onDismiss = { removing = false },
            onConfirm = onDelete,
        )
    }
}

@Composable
private fun AddServerDialog(onDismiss: () -> Unit, onAdd: (String, String) -> Unit) {
    var name by rememberSaveable { mutableStateOf("") }
    var url by rememberSaveable { mutableStateOf("") }
    val check = checkUrl(url)
    val note = when (check) {
        UrlCheck.INVALID -> R.string.url_invalid
        UrlCheck.INSECURE -> R.string.url_insecure
        else -> R.string.server_address_hint
    }
    val canAdd = url.isNotBlank() && check != UrlCheck.INVALID
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.server_add_title)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(Space.s)) {
                OutlinedTextField(
                    name,
                    { name = it },
                    Modifier.fillMaxWidth(),
                    label = { Text(stringResource(R.string.server_name)) },
                    supportingText = { Text(stringResource(R.string.server_name_hint)) },
                    singleLine = true,
                )
                OutlinedTextField(
                    url,
                    { url = it },
                    Modifier.fillMaxWidth(),
                    label = { Text(stringResource(R.string.server_address)) },
                    supportingText = { Text(stringResource(note)) },
                    isError = check == UrlCheck.INVALID,
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, keyboardType = KeyboardType.Uri),
                )
            }
        },
        dismissButton = { TextAction(R.string.common_cancel, onClick = onDismiss) },
        confirmButton = {
            TextAction(R.string.server_add, enabled = canAdd) { onAdd(name, url) }
        },
    )
}

/** 저장한 값으로 시험하고 결과를 그 자리에 남긴다. [inputs]가 바뀌면 앞의 결과는 의미가 없으므로 지운다. */
@Composable
private fun <T> ConnectionTest(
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

/** 직접 입력한 주소가 내놓는 모델에서 고른다. */
@Composable
private fun ModelPicker(settings: Settings, secrets: Set<SecretKey>, onPick: (String) -> Unit) {
    val ui = LocalUi.current
    val scope = rememberCoroutineScope()
    var loading by remember { mutableStateOf(false) }
    var models by remember(settings.customLlmUrl, secrets) { mutableStateOf<List<String>?>(null) }
    Column(Modifier.padding(horizontal = Space.s)) {
        TextAction(R.string.processing_models_load, enabled = !loading && settings.customLlmUrl.isNotBlank()) {
            scope.launch {
                loading = true
                try {
                    val found = ui.data.io { customLlmModels() }
                    if (found.isEmpty()) ui.act.show(R.string.processing_models_empty) else models = found
                } catch (e: CoreException) {
                    ui.act.show(e.problem().toText())
                } finally {
                    loading = false
                }
            }
        }
        if (loading) LinearProgressIndicator(Modifier.fillMaxWidth().padding(horizontal = Space.s))
    }
    models?.let { found ->
        val close = { models = null }
        AlertDialog(
            onDismissRequest = close,
            title = { Text(stringResource(R.string.field_model)) },
            text = {
                LazyColumn {
                    items(modelChoices(settings.customLlmModel, found)) { model ->
                        RadioLine(model, null, model == settings.customLlmModel) {
                            close()
                            onPick(model)
                        }
                    }
                }
            },
            confirmButton = { TextAction(R.string.common_cancel, onClick = close) },
        )
    }
}

@Composable
private fun ModelStatus.describe(): String = when {
    model.isBlank() -> stringResource(R.string.server_no_model)
    ready -> stringResource(R.string.server_model_ready, model)
    else -> stringResource(R.string.server_model_not_ready, model)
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
fun SecretField(key: SecretKey, stored: Boolean, optional: Boolean = false) {
    val ui = LocalUi.current
    val name = stringResource(if (key == SecretKey.SERVER_TOKEN) R.string.server_token else R.string.field_api_key)
    SecretInputField(
        stateKey = key,
        label = name,
        deleteTitle = stringResource(R.string.secret_delete_title, name),
        stored = stored,
        optional = optional,
        sourceHint = key.where(),
        onSave = { value -> ui.data.io { setSecret(key, value) } },
        onDelete = { ui.data.io { setSecret(key, "") } },
    )
}

@Composable
private fun ServerTokenField(serverId: String, serverLabel: String, stored: Boolean) {
    val ui = LocalUi.current
    val label = stringResource(R.string.server_token)
    SecretInputField(
        stateKey = "server_token:$serverId",
        label = label,
        deleteTitle = stringResource(R.string.secret_delete_title, serverLabel),
        stored = stored,
        optional = false,
        sourceHint = R.string.secret_from_server,
        onSave = { value -> ui.data.io { setServerToken(serverId, value) } },
        onDelete = { ui.data.io { setServerToken(serverId, "") } },
    )
}

@Composable
private fun SecretInputField(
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
    Column(Modifier.padding(horizontal = Space.l, vertical = Space.s)) {
        OutlinedSecureTextField(
            draft,
            Modifier.fillMaxWidth(),
            label = { Text(label) },
            supportingText = {
                Text(
                    stringResource(
                        when {
                            stored -> R.string.secret_stored
                            optional -> R.string.secret_optional
                            else -> sourceHint
                        },
                    ),
                )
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
