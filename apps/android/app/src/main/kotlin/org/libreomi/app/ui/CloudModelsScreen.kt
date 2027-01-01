package org.libreomi.app.ui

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
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.launch
import org.libreomi.app.R
import uniffi.weft.Backend
import uniffi.weft.CloudLlm
import uniffi.weft.CloudStt
import uniffi.weft.CoreException
import uniffi.weft.CustomHeader
import uniffi.weft.SecretKey
import uniffi.weft.Settings
import uniffi.weft.opencodeGoPreset

/** OpenAI 호환 서비스의 공개된 주소(OpenCode Go는 코어 FFI `opencodeGoPreset()`을 재사용한다). */
private val STATIC_CUSTOM_PRESETS = listOf(
    "OpenRouter" to "https://openrouter.ai/api/v1",
    "Ollama" to "http://localhost:11434/v1",
)

@Composable
fun CloudModelsScreen() {
    val ui = LocalUi.current
    val settings by ui.data.settings.collectAsStateWithLifecycle()
    val secrets = rememberSecrets().valueOrNull().orEmpty()
    fun save(change: Settings.() -> Settings) = ui.act.run { ui.data.updateSettings(change) }
    val lockReason = settings.egressPolicy.backendLockReason(Backend.CLOUD)

    CardScreen(stringResource(R.string.cloud_models_title)) {
        if (lockReason != null) {
            NoticeCard(
                R.drawable.ic_shield_check,
                stringResource(lockReason),
                MaterialTheme.colorScheme.warn,
                stringResource(R.string.egress_section_locked),
            ) {
                TextAction(R.string.processing_open) { ui.go(Routes.PROCESSING) }
            }
        }
        CloudSttSection(settings, secrets, ::save)
        CloudLlmSection(settings, secrets, ::save)
        Hint(stringResource(R.string.processing_note))
    }
}

@Composable
private fun CloudSttSection(
    settings: Settings,
    secrets: Set<SecretKey>,
    save: (Settings.() -> Settings) -> Unit,
) {
    val isActive = settings.usesCloudStt()
    val isFallback = isActive && settings.stt != Backend.CLOUD
    Section(R.string.processing_cloud_stt) {
        if (!isActive) {
            Hint(
                stringResource(R.string.cloud_models_inactive_stt),
                Modifier.padding(horizontal = Space.l, vertical = Space.s),
            )
        } else if (isFallback) {
            Hint(
                stringResource(R.string.fallback_section_note),
                Modifier.padding(horizontal = Space.l, vertical = Space.s),
            )
        }
        for (provider in listOf(CloudStt.GEMINI, CloudStt.DEEPGRAM)) {
            val key = provider.secret()
            val keyStatus = stringResource(if (key in secrets) R.string.cloud_key_status_set else R.string.cloud_key_status_unset)
            val savedModel = settings.cloudSttModelFor(provider)
            val modelText = if (savedModel.isNotEmpty()) {
                stringResource(R.string.cloud_provider_row_model, savedModel)
            } else {
                stringResource(R.string.cloud_provider_row_default_model)
            }
            RadioLine(
                title = stringResource(provider.label()),
                subtitle = stringResource(R.string.cloud_provider_row_status, keyStatus, modelText),
                selected = settings.cloudStt == provider,
            ) {
                save { withCloudSttProvider(provider) }
            }
        }
        val selectedKey = settings.cloudStt.secret()
        val selectedLabel = stringResource(settings.cloudStt.label())
        SecretField(
            key = selectedKey,
            stored = selectedKey in secrets,
            providerLabel = selectedLabel,
        )
        SettingField(
            R.string.field_model,
            settings.cloudSttModelFor(settings.cloudStt),
            hint = R.string.processing_model_default,
        ) { model ->
            save { withCloudSttModel(settings.cloudStt, model) }
        }
    }
}

@Composable
private fun CloudLlmSection(
    settings: Settings,
    secrets: Set<SecretKey>,
    save: (Settings.() -> Settings) -> Unit,
) {
    val ui = LocalUi.current
    val isActive = settings.usesCloudLlm()
    val isFallback = isActive && settings.llm != Backend.CLOUD
    val provider = settings.cloudLlm
    val openCodePreset = remember { opencodeGoPreset() }

    Section(R.string.processing_cloud_llm) {
        if (!isActive) {
            Hint(
                stringResource(R.string.cloud_models_inactive_llm),
                Modifier.padding(horizontal = Space.l, vertical = Space.s),
            )
        } else if (isFallback) {
            Hint(
                stringResource(R.string.fallback_section_note),
                Modifier.padding(horizontal = Space.l, vertical = Space.s),
            )
        }
        for (option in listOf(CloudLlm.OPEN_AI, CloudLlm.GEMINI, CloudLlm.ANTHROPIC, CloudLlm.CUSTOM)) {
            val savedModel = settings.cloudLlmModelFor(option)
            val modelText = if (savedModel.isNotEmpty()) {
                stringResource(R.string.cloud_provider_row_model, savedModel)
            } else {
                stringResource(R.string.cloud_provider_row_default_model)
            }
            val statusPrefix = if (option == CloudLlm.CUSTOM) {
                stringResource(
                    if (settings.customLlmUrl.isNotBlank()) {
                        R.string.cloud_provider_custom_url_set
                    } else {
                        R.string.cloud_provider_custom_url_unset
                    },
                )
            } else {
                stringResource(
                    if (option.secret() in secrets) R.string.cloud_key_status_set else R.string.cloud_key_status_unset,
                )
            }
            val subtitle = if (option == CloudLlm.CUSTOM) {
                stringResource(R.string.cloud_provider_custom_status, statusPrefix, modelText)
            } else {
                stringResource(R.string.cloud_provider_row_status, statusPrefix, modelText)
            }
            RadioLine(
                title = stringResource(option.label()),
                subtitle = subtitle,
                selected = provider == option,
            ) {
                save { withCloudLlmProvider(option) }
            }
        }
        if (shouldShowCustomLlmConfig(provider)) {
            Column(Modifier.padding(horizontal = Space.l, vertical = Space.xs), Arrangement.spacedBy(Space.hair)) {
                Text(stringResource(R.string.cloud_presets_title), style = MaterialTheme.typography.titleSmall)
                Hint(stringResource(R.string.cloud_preset_opencode_go_hint))
            }
            FlowRow(Modifier.padding(horizontal = Space.s)) {
                TextButton({ save { applyOpenCodeGoPreset(openCodePreset) } }) {
                    Text(stringResource(R.string.cloud_preset_opencode_go))
                }
                for ((name, url) in STATIC_CUSTOM_PRESETS) {
                    TextButton({ save { copy(customLlmUrl = url) } }) { Text(name) }
                }
            }
            SettingField(R.string.field_address, settings.customLlmUrl, url = true, hint = R.string.processing_custom_hint) {
                save { copy(customLlmUrl = it) }
            }
            CustomHeadersEditor(
                headers = settings.customLlmHeaders,
                openCodeTemplateValue = openCodePreset.headerValue,
                onChange = { next -> save { copy(customLlmHeaders = next) } },
            )
        }
        val currentModel = settings.cloudLlmModelFor(provider)
        SettingField(
            R.string.field_model,
            currentModel,
            hint = if (provider == CloudLlm.CUSTOM) null else R.string.processing_model_default,
        ) { model ->
            save { withCloudLlmModel(provider, model) }
        }
        CloudLlmModelPicker(settings, secrets, provider, currentModel) { picked ->
            save { withCloudLlmModel(provider, picked) }
        }
        val key = provider.secret()
        val stored = key in secrets
        if (settings.cloudStt.secret() == key) {
            val statusText = stringResource(if (stored) R.string.cloud_key_status_set else R.string.cloud_key_status_unset)
            Column(Modifier.padding(horizontal = Space.l, vertical = Space.s), Arrangement.spacedBy(Space.hair)) {
                Hint(
                    stringResource(R.string.cloud_provider_key_status, statusText),
                    color = if (stored) MaterialTheme.colorScheme.ok else MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Hint(stringResource(R.string.secret_shared))
            }
        } else {
            SecretField(
                key = key,
                stored = stored,
                optional = provider == CloudLlm.CUSTOM,
                providerLabel = stringResource(provider.label()),
            )
        }
        val lockReason = settings.egressPolicy.backendLockReason(Backend.CLOUD)
        val canTest = canTestCloudLlm(settings, secrets)
        if (lockReason != null) {
            Hint(
                stringResource(lockReason),
                Modifier.padding(horizontal = Space.l, vertical = Space.xs),
                color = MaterialTheme.colorScheme.warn,
            )
        }
        val inputs = listOf(
            provider,
            currentModel,
            settings.customLlmUrl,
            settings.customLlmHeaders,
            secrets,
            settings.egressPolicy,
        )
        ConnectionTest(canTest, inputs, { testCloudLlm(provider) }, R.string.llm_test_hint) {
            NoticeCard(R.drawable.ic_circle_check, stringResource(R.string.llm_test_ok), MaterialTheme.colorScheme.ok)
        }
    }
}

@Composable
private fun CloudLlmModelPicker(
    settings: Settings,
    secrets: Set<SecretKey>,
    provider: CloudLlm,
    currentModel: String,
    onPick: (String) -> Unit,
) {
    val ui = LocalUi.current
    val scope = rememberCoroutineScope()
    val canLoad = canLoadCloudLlmModels(settings, secrets, provider)
    val resetKey = listOf(provider, settings.customLlmUrl, settings.customLlmHeaders, secrets, settings.egressPolicy)
    var loading by remember { mutableStateOf(false) }
    var models by remember(resetKey) { mutableStateOf<List<String>?>(null) }
    var loadError by remember(resetKey) { mutableStateOf<Problem?>(null) }

    Column(Modifier.padding(horizontal = Space.l, vertical = Space.xs), Arrangement.spacedBy(Space.xs)) {
        if (!canLoad) {
            Hint(
                stringResource(
                    if (provider == CloudLlm.CUSTOM) {
                        R.string.cloud_models_load_needs_url
                    } else {
                        R.string.cloud_models_load_needs_key
                    },
                ),
            )
        }
        TextAction(R.string.processing_models_load, enabled = !loading && canLoad) {
            scope.launch {
                loading = true
                loadError = null
                try {
                    val found = ui.data.io { listCloudLlmModels(provider) }
                    if (found.isEmpty()) {
                        ui.act.show(R.string.processing_models_empty)
                    } else {
                        models = found
                    }
                } catch (e: CoreException) {
                    loadError = e.problem()
                } finally {
                    loading = false
                }
            }
        }
        if (loading) LinearProgressIndicator(Modifier.fillMaxWidth())
        loadError?.let { problem ->
            NoticeCard(
                R.drawable.ic_triangle_exclamation_point,
                stringResource(R.string.cloud_models_load_failed),
                MaterialTheme.colorScheme.warn,
                problem.detail ?: stringResource(problem.text),
            )
        }
    }
    models?.let { found ->
        val close = { models = null }
        AlertDialog(
            onDismissRequest = close,
            title = { Text(stringResource(R.string.field_model)) },
            text = {
                LazyColumn {
                    items(modelChoices(currentModel, found)) { model ->
                        RadioLine(model, null, model == currentModel) {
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
private fun CustomHeadersEditor(
    headers: List<CustomHeader>,
    openCodeTemplateValue: String,
    onChange: (List<CustomHeader>) -> Unit,
) {
    var editingIndex by remember { mutableStateOf<Int?>(null) }
    var adding by remember { mutableStateOf(false) }
    var deletingIndex by remember { mutableStateOf<Int?>(null) }

    Column(Modifier.fillMaxWidth().padding(horizontal = Space.l, vertical = Space.s), Arrangement.spacedBy(Space.xs)) {
        Row(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(stringResource(R.string.cloud_headers_title), style = MaterialTheme.typography.titleSmall, modifier = Modifier.weight(1f))
            TextAction(R.string.cloud_header_add) { adding = true }
        }
        Hint(stringResource(R.string.cloud_headers_hint))
        Hint(stringResource(R.string.cloud_headers_reserved_note))
        if (headers.isEmpty()) {
            Hint(stringResource(R.string.cloud_headers_empty))
        }
        headers.forEachIndexed { index, header ->
            key(index, header.name) {
                // 사용자가 넣은 헤더 값 원문(토큰 가능성)은 목록에 노출하지 않는다. 공개 OpenCode Go 템플릿만 그대로 표시한다.
                val valueSummary = when {
                    isPublicCustomHeaderValue(header.value, openCodeTemplateValue) -> header.value
                    headerUsesSessionTemplate(header.value) ->
                        "${stringResource(R.string.cloud_header_value_hidden)} · ${stringResource(R.string.cloud_header_value_session_badge)}"
                    else -> stringResource(R.string.cloud_header_value_hidden)
                }
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(Space.s),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(Modifier.weight(1f)) {
                        Text(header.name)
                        Hint(valueSummary)
                    }
                    IconAction(R.drawable.ic_pencil, R.string.server_edit) { editingIndex = index }
                    IconAction(R.drawable.ic_trash, R.string.common_delete) { deletingIndex = index }
                }
            }
        }
    }

    if (adding) {
        CustomHeaderDialog(
            title = stringResource(R.string.cloud_header_add_title),
            initial = null,
            openCodeTemplateValue = openCodeTemplateValue,
            onDismiss = { adding = false },
            onSave = { header ->
                adding = false
                onChange(upsertCustomHeader(headers, header))
            },
        )
    }
    editingIndex?.let { index ->
        val current = headers.getOrNull(index)
        if (current != null) {
            CustomHeaderDialog(
                title = stringResource(R.string.cloud_header_edit_title),
                initial = current,
                openCodeTemplateValue = openCodeTemplateValue,
                onDismiss = { editingIndex = null },
                onSave = { header ->
                    editingIndex = null
                    onChange(updateCustomHeaderAt(headers, index, header))
                },
            )
        } else {
            editingIndex = null
        }
    }
    deletingIndex?.let { index ->
        val current = headers.getOrNull(index)
        if (current != null) {
            ConfirmDialog(
                stringResource(R.string.cloud_header_delete_title, current.name),
                stringResource(R.string.cloud_header_delete_body),
                R.string.common_delete,
                onDismiss = { deletingIndex = null },
            ) {
                onChange(removeCustomHeaderAt(headers, index))
            }
        } else {
            deletingIndex = null
        }
    }
}

@Composable
private fun CustomHeaderDialog(
    title: String,
    initial: CustomHeader?,
    openCodeTemplateValue: String,
    onDismiss: () -> Unit,
    onSave: (CustomHeader) -> Unit,
) {
    // 헤더 값은 비밀 토큰을 담을 수 있으므로 rememberSaveable에 절대 넣지 않고,
    // 편집 모드에서도 기존 값을 TextFieldState에 프리필하거나 평문 보기 토글을 두지 않는다.
    var name by remember(initial) { mutableStateOf(initial?.name.orEmpty()) }
    val valueState = remember(initial) { TextFieldState() }
    var errorRes by remember(initial) { mutableStateOf<Int?>(null) }
    val isPublicInitial = initial != null && isPublicCustomHeaderValue(initial.value, openCodeTemplateValue)
    val isSecretInitial = initial != null && !isPublicInitial
    val usesSessionTemplate = initial != null && headerUsesSessionTemplate(initial.value)

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(title) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(Space.s)) {
                OutlinedTextField(
                    name,
                    {
                        name = it
                        errorRes = null
                    },
                    Modifier.fillMaxWidth(),
                    label = { Text(stringResource(R.string.cloud_header_name)) },
                    supportingText = { Text(stringResource(R.string.cloud_header_name_hint)) },
                    isError = errorRes != null,
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(autoCorrectEnabled = false),
                )
                if (isPublicInitial) {
                    Hint(stringResource(R.string.cloud_header_value_current_public, openCodeTemplateValue))
                } else if (isSecretInitial) {
                    val statusLine = if (usesSessionTemplate) {
                        "${stringResource(R.string.cloud_header_value_kept_notice)} · ${stringResource(R.string.cloud_header_value_session_badge)}"
                    } else {
                        stringResource(R.string.cloud_header_value_kept_notice)
                    }
                    Hint(statusLine)
                }
                OutlinedSecureTextField(
                    valueState,
                    Modifier.fillMaxWidth(),
                    label = { Text(stringResource(R.string.cloud_header_value)) },
                    placeholder = if (initial != null) {
                        { Text(stringResource(R.string.cloud_header_value_replace_hint)) }
                    } else {
                        null
                    },
                    supportingText = {
                        val message = errorRes ?: if (initial != null) {
                            R.string.cloud_header_value_replace_hint
                        } else {
                            R.string.cloud_header_value_hint
                        }
                        Text(stringResource(message))
                    },
                    isError = errorRes != null,
                    textObfuscationMode = TextObfuscationMode.Hidden,
                )
            }
        },
        dismissButton = { TextAction(R.string.common_cancel, onClick = onDismiss) },
        confirmButton = {
            TextAction(R.string.common_save) {
                val trimmedName = name.trim()
                val nextValue = resolveCustomHeaderSaveValue(initial, valueState.text.toString())
                val validationError = validateCustomHeaderError(trimmedName, nextValue)
                if (validationError != null) {
                    errorRes = validationError
                } else {
                    onSave(CustomHeader(name = trimmedName, value = nextValue))
                }
            }
        },
    )
}
