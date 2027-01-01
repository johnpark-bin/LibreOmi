package org.libreomi.app.ui

import androidx.annotation.StringRes
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.ui.res.stringResource
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import java.net.URI
import java.util.UUID
import org.libreomi.app.R
import org.libreomi.app.inference.COHERE_NANO_MODEL_ID
import org.libreomi.app.inference.ModelInfo
import org.libreomi.app.inference.ModelKind
import org.libreomi.app.inference.ModelManager
import org.libreomi.app.inference.ModelState
import org.libreomi.app.inference.NEMOTRON_1120MS_MODEL_ID
import org.libreomi.app.inference.NEMOTRON_160MS_MODEL_ID
import org.libreomi.app.inference.NEMOTRON_320MS_MODEL_ID
import org.libreomi.app.inference.NEMOTRON_MODEL_ID
import org.libreomi.app.inference.QWEN3_ASR_06B_MODEL_ID
import org.libreomi.app.inference.SENSE_VOICE_MODEL_ID
import org.libreomi.app.inference.TINYASR_EN_ID
import org.libreomi.app.inference.TINYASR_JA_ID
import org.libreomi.app.inference.TINYASR_KO_ID
import org.libreomi.app.inference.TINYASR_LANGUAGE_PACK_IDS
import org.libreomi.app.inference.TINYASR_LID_ID
import org.libreomi.app.inference.TINYASR_MODEL_ID
import org.libreomi.app.inference.TINYASR_VAD_ID
import org.libreomi.app.inference.TINYASR_ZH_ID
import org.libreomi.app.inference.TinyAsrStatus
import org.libreomi.app.inference.WHISPER_SMALL_MODEL_ID
import org.libreomi.app.inference.WHISPER_TURBO_MODEL_ID
import org.libreomi.app.inference.isTinyAsrModelId
import org.libreomi.app.inference.tinyAsrStatus
import uniffi.weft.Backend
import uniffi.weft.CloudLlm
import uniffi.weft.CloudStt
import uniffi.weft.CoreException
import uniffi.weft.CustomHeader
import uniffi.weft.EgressPolicy
import uniffi.weft.OpenCodeGoPreset
import uniffi.weft.SecretKey
import uniffi.weft.ServerProfile
import uniffi.weft.Settings
import uniffi.weft.Topic
import uniffi.weft.validateCustomHeader

const val DEFAULT_SERVER_ID = "default"

/** 고른 구성에 아직 없는 것. 전사를 막는 것과 요약·답변·예비 경로만 막는 것을 나눈다. */
enum class Gap(@param:StringRes val text: Int, val blocksSpeech: Boolean) {
    STT_MODEL(R.string.failure_no_stt_model, true),
    STT_VAD_MODEL(R.string.failure_no_stt_vad_model, true),
    STT_LID_MODEL(R.string.failure_no_tinylid_model, true),
    STT_LANGUAGE_UNSUPPORTED(R.string.gap_stt_language_unsupported, true),
    STT_KEY(R.string.gap_stt_key, true),
    SERVER_ADDRESS(R.string.failure_no_address, true),
    SERVER_NONE_ACTIVE(R.string.gap_server_none_active, true),
    SERVER_TOKEN(R.string.failure_no_token, true),
    SERVER_PARTIAL_TOKEN(R.string.gap_server_partial_token, false),
    LLM_MODEL(R.string.failure_no_llm_model, false),
    LLM_KEY(R.string.gap_llm_key, false),
    LLM_ADDRESS(R.string.gap_llm_address, false),
    LLM_SERVER(R.string.gap_llm_server, false),
    FALLBACK_STT_MODEL(R.string.gap_fallback_stt_model, false),
    FALLBACK_STT_VAD_MODEL(R.string.gap_fallback_stt_vad_model, false),
    FALLBACK_STT_LID_MODEL(R.string.gap_fallback_stt_lid_model, false),
    FALLBACK_STT_LANGUAGE_UNSUPPORTED(R.string.gap_fallback_stt_language_unsupported, false),
    FALLBACK_STT_KEY(R.string.gap_fallback_stt_key, false),
    FALLBACK_LLM_MODEL(R.string.gap_fallback_llm_model, false),
    FALLBACK_LLM_KEY(R.string.gap_fallback_llm_key, false),
    FALLBACK_LLM_ADDRESS(R.string.gap_fallback_llm_address, false),
    FALLBACK_SERVER(R.string.gap_fallback_server, false),
    STT_BLOCKED_BY_POLICY(R.string.gap_stt_blocked_by_policy, true),
    LLM_BLOCKED_BY_POLICY(R.string.gap_llm_blocked_by_policy, false),
}

/** 고른 모델. 고르지 않았거나 모르는 이름이면 권장 모델, 그것도 없으면 같은 종류의 첫 모델이다. */
fun List<ModelInfo>.chosen(kind: ModelKind, id: String): ModelInfo? =
    find { it.kind == kind && it.id == id }
        ?: find { it.kind == kind && it.recommended }
        ?: firstOrNull { it.kind == kind }

/** 말하는 언어 선택지(자동 감지 + 한/영/일/중). */
val SPOKEN_LANGUAGE_CHOICES: List<Pair<String, Int>> = listOf(
    "" to R.string.processing_language_auto,
    "ko" to R.string.language_korean,
    "en" to R.string.language_english,
    "ja" to R.string.language_japanese,
    "zh" to R.string.language_chinese,
)

val KNOWN_PLATFORM_STT_IDS: Set<String> = setOf(
    NEMOTRON_160MS_MODEL_ID,
    NEMOTRON_320MS_MODEL_ID,
    NEMOTRON_MODEL_ID,
    NEMOTRON_1120MS_MODEL_ID,
    COHERE_NANO_MODEL_ID,
    SENSE_VOICE_MODEL_ID,
    QWEN3_ASR_06B_MODEL_ID,
    WHISPER_SMALL_MODEL_ID,
    WHISPER_TURBO_MODEL_ID,
)

/**
 * 현재 `onDeviceSttModel`이 UI에서 가리키는 실효 모델 ID(`tinyasr` 또는 플랫폼 모델 ID).
 * 빈 값(`""`)은 `Nemotron 3.5`가 이미 설치된 경우에만 호환을 위해 `Nemotron`으로 유지하고,
 * 별도 권장 플랫폼 STT 모델이 없으면 기본 권장 엔진인 `TinyASR`로 해석한다.
 */
fun effectiveOnDeviceSttId(
    platformModels: List<ModelInfo>,
    id: String,
    states: Map<String, ModelState> = emptyMap(),
): String = when {
    isTinyAsrModelId(id) -> TINYASR_MODEL_ID
    id in KNOWN_PLATFORM_STT_IDS -> id
    id.isBlank() && states[NEMOTRON_MODEL_ID] == ModelState.Ready -> NEMOTRON_MODEL_ID
    id.isBlank() -> platformModels.find { it.kind == ModelKind.STT && it.recommended }?.id ?: TINYASR_MODEL_ID
    else -> platformModels.chosen(ModelKind.STT, id)?.id ?: id
}

/** 미설치 경고 카드에 표시할 온디바이스 전사 모델 이름. 알 수 없으면 `null`. */
fun onDeviceSttDisplayName(
    modelId: String,
    platformModels: List<ModelInfo> = emptyList(),
    states: Map<String, ModelState> = emptyMap(),
): String? {
    val effectiveId = effectiveOnDeviceSttId(platformModels, modelId, states)
    return when {
        isTinyAsrModelId(effectiveId) -> "TinyASR"
        effectiveId == COHERE_NANO_MODEL_ID -> "Cohere Transcribe 2.0 Nano"
        effectiveId == SENSE_VOICE_MODEL_ID -> "SenseVoice Small"
        effectiveId == QWEN3_ASR_06B_MODEL_ID -> "Qwen3-ASR 0.6B"
        effectiveId == WHISPER_SMALL_MODEL_ID -> "Whisper small"
        effectiveId == WHISPER_TURBO_MODEL_ID -> "Whisper large-v3-turbo"
        effectiveId == NEMOTRON_160MS_MODEL_ID ||
            effectiveId == NEMOTRON_320MS_MODEL_ID ||
            effectiveId == NEMOTRON_MODEL_ID ||
            effectiveId == NEMOTRON_1120MS_MODEL_ID -> "Nemotron 3.5"
        else -> platformModels.find { it.kind == ModelKind.STT && it.id == effectiveId }?.name
            ?.trim()
            ?.takeIf { it.isNotEmpty() }
    }
}

/** 경고 카드에 넣을 문자열 리소스와 선택적 서식 인자. */
data class GapMessage(@param:StringRes val text: Int, val arg: String? = null)

/** 온디바이스 STT 미설치 경고에는 실제 선택 모델명을 넣고, 나머지 항목은 기본 문구를 쓴다. */
fun Gap.message(
    settings: Settings,
    platformModels: List<ModelInfo> = emptyList(),
    states: Map<String, ModelState> = emptyMap(),
): GapMessage {
    val modelName = when (this) {
        Gap.STT_MODEL, Gap.FALLBACK_STT_MODEL ->
            onDeviceSttDisplayName(settings.onDeviceSttModel, platformModels, states)
        else -> null
    }
    return when {
        this == Gap.STT_MODEL && modelName != null -> GapMessage(R.string.gap_stt_model_named, modelName)
        this == Gap.FALLBACK_STT_MODEL && modelName != null ->
            GapMessage(R.string.gap_fallback_stt_model_named, modelName)
        else -> GapMessage(text)
    }
}

@Composable
fun Gap.displayText(
    settings: Settings,
    platformModels: List<ModelInfo>,
    states: Map<String, ModelState> = emptyMap(),
): String {
    val msg = message(settings, platformModels, states)
    return if (msg.arg != null) stringResource(msg.text, msg.arg) else stringResource(msg.text)
}

@StringRes
fun tinyAsrPackDescription(id: String): Int? = when (id) {
    TINYASR_KO_ID -> R.string.models_tinyasr_pack_ko
    TINYASR_EN_ID -> R.string.models_tinyasr_pack_en
    TINYASR_JA_ID -> R.string.models_tinyasr_pack_ja
    TINYASR_ZH_ID -> R.string.models_tinyasr_pack_zh
    TINYASR_LID_ID -> R.string.models_tinyasr_pack_lid
    TINYASR_VAD_ID -> R.string.models_tinyasr_pack_vad
    else -> null
}

fun readyTinyAsrPackCount(states: Map<String, ModelState>): Int =
    TINYASR_LANGUAGE_PACK_IDS.values.count { states[it] == ModelState.Ready }

@StringRes
fun TinyAsrStatus.choiceLabel(): Int = when (this) {
    TinyAsrStatus.READY -> R.string.models_tinyasr_choice_recommended
    TinyAsrStatus.MISSING_PACK -> R.string.models_tinyasr_choice_missing
    TinyAsrStatus.MISSING_VAD -> R.string.models_tinyasr_choice_vad_missing
    TinyAsrStatus.MISSING_LID -> R.string.models_tinyasr_choice_lid_missing
    TinyAsrStatus.UNSUPPORTED_LANGUAGE -> R.string.models_tinyasr_choice_unsupported
}

fun Gap.targetRoute(): String = when (this) {
    Gap.STT_MODEL,
    Gap.STT_VAD_MODEL,
    Gap.STT_LID_MODEL,
    Gap.FALLBACK_STT_MODEL,
    Gap.FALLBACK_STT_VAD_MODEL,
    Gap.FALLBACK_STT_LID_MODEL,
    -> Routes.models(ModelFilter.STT)
    Gap.LLM_MODEL,
    Gap.FALLBACK_LLM_MODEL,
    -> Routes.models(ModelFilter.LLM)
    Gap.STT_KEY,
    Gap.LLM_KEY,
    Gap.LLM_ADDRESS,
    Gap.FALLBACK_STT_KEY,
    Gap.FALLBACK_LLM_KEY,
    Gap.FALLBACK_LLM_ADDRESS,
    -> Routes.CLOUD_MODELS
    Gap.SERVER_ADDRESS,
    Gap.SERVER_NONE_ACTIVE,
    Gap.SERVER_TOKEN,
    Gap.SERVER_PARTIAL_TOKEN,
    Gap.LLM_SERVER,
    Gap.FALLBACK_SERVER,
    -> Routes.SERVERS
    Gap.STT_LANGUAGE_UNSUPPORTED,
    Gap.FALLBACK_STT_LANGUAGE_UNSUPPORTED,
    Gap.STT_BLOCKED_BY_POLICY,
    Gap.LLM_BLOCKED_BY_POLICY,
    -> Routes.PROCESSING
}

@StringRes
fun Gap.actionLabel(): Int = when (targetRoute()) {
    Routes.models(ModelFilter.STT) -> R.string.gap_open_stt_models
    Routes.models(ModelFilter.LLM) -> R.string.gap_open_llm_models
    Routes.CLOUD_MODELS -> R.string.gap_open_cloud_models
    Routes.SERVERS -> R.string.gap_open_servers
    else -> R.string.processing_open
}

/** 전사 차단 항목을 우선해 중복 없는 바로가기 `(route, labelRes)` 목록을 만든다. */
fun gapShortcuts(gaps: List<Gap>): List<Pair<String, Int>> {
    val seen = mutableSetOf<String>()
    return buildList {
        for (gap in gaps.sortedByDescending { it.blocksSpeech }) {
            val route = gap.targetRoute()
            if (seen.add(route)) add(route to gap.actionLabel())
        }
    }
}

fun CloudStt.secret(): SecretKey = when (this) {
    CloudStt.GEMINI -> SecretKey.GEMINI
    CloudStt.DEEPGRAM -> SecretKey.DEEPGRAM
}

fun CloudStt.modelKey(): String = when (this) {
    CloudStt.GEMINI -> "gemini"
    CloudStt.DEEPGRAM -> "deepgram"
}

@StringRes
fun CloudStt.label(): Int = when (this) {
    CloudStt.GEMINI -> R.string.cloud_provider_gemini
    CloudStt.DEEPGRAM -> R.string.cloud_provider_deepgram
}

@StringRes
fun CloudStt.shortLabel(): Int = when (this) {
    CloudStt.GEMINI -> R.string.cloud_provider_gemini_short
    CloudStt.DEEPGRAM -> R.string.cloud_provider_deepgram
}

fun CloudLlm.secret(): SecretKey = when (this) {
    CloudLlm.GEMINI -> SecretKey.GEMINI
    CloudLlm.OPEN_AI -> SecretKey.OPEN_AI
    CloudLlm.ANTHROPIC -> SecretKey.ANTHROPIC
    CloudLlm.CUSTOM -> SecretKey.CUSTOM_LLM
}

fun CloudLlm.modelKey(): String = when (this) {
    CloudLlm.GEMINI -> "gemini"
    CloudLlm.OPEN_AI -> "open_ai"
    CloudLlm.ANTHROPIC -> "anthropic"
    CloudLlm.CUSTOM -> "custom"
}

@StringRes
fun CloudLlm.label(): Int = when (this) {
    CloudLlm.OPEN_AI -> R.string.cloud_provider_openai
    CloudLlm.GEMINI -> R.string.cloud_provider_gemini
    CloudLlm.ANTHROPIC -> R.string.cloud_provider_anthropic
    CloudLlm.CUSTOM -> R.string.processing_custom
}

@StringRes
fun CloudLlm.shortLabel(): Int = when (this) {
    CloudLlm.OPEN_AI -> R.string.cloud_provider_openai
    CloudLlm.GEMINI -> R.string.cloud_provider_gemini_short
    CloudLlm.ANTHROPIC -> R.string.cloud_provider_anthropic_short
    CloudLlm.CUSTOM -> R.string.processing_custom_short
}

/** 지정한 클라우드 STT 제공자의 선택 모델명(코어 `Settings::cloud_stt_model_for` 미러링). */
fun Settings.cloudSttModelFor(provider: CloudStt = cloudStt): String {
    cloudSttModels[provider.modelKey()]?.trim()?.takeIf { it.isNotEmpty() }?.let { return it }
    return if (cloudStt == provider) cloudSttModel.trim() else ""
}

/** 클라우드 STT 제공자를 바꾸면서 기존 제공자 모델명을 맵에 보존하고 대상 제공자 모델을 복원한다. */
fun Settings.withCloudSttProvider(next: CloudStt): Settings {
    val map = cloudSttModels.toMutableMap()
    val currentKey = cloudStt.modelKey()
    val currentSingle = cloudSttModel.trim()
    if (currentKey !in map && currentSingle.isNotEmpty()) {
        map[currentKey] = currentSingle
    }
    return copy(
        cloudStt = next,
        cloudSttModels = map,
        cloudSttModel = map[next.modelKey()].orEmpty(),
    )
}

/** 지정한 클라우드 STT 제공자의 선택 모델명을 갱신하고 활성 제공자면 단일 필드를 미러링한다. */
fun Settings.withCloudSttModel(provider: CloudStt, model: String): Settings {
    val trimmed = model.trim()
    val map = cloudSttModels.toMutableMap()
    if (trimmed.isEmpty()) map.remove(provider.modelKey()) else map[provider.modelKey()] = trimmed
    return copy(
        cloudSttModels = map,
        cloudSttModel = if (cloudStt == provider) trimmed else cloudSttModel,
    )
}

/** 지정한 클라우드 LLM 제공자의 선택 모델명(코어 `Settings::cloud_llm_model_for` 미러링). */
fun Settings.cloudLlmModelFor(provider: CloudLlm = cloudLlm): String {
    cloudLlmModels[provider.modelKey()]?.trim()?.takeIf { it.isNotEmpty() }?.let { return it }
    if (provider == CloudLlm.CUSTOM) {
        customLlmModel.trim().takeIf { it.isNotEmpty() }?.let { return it }
    }
    return if (cloudLlm == provider) cloudLlmModel.trim() else ""
}

/** 클라우드 LLM 제공자를 바꾸면서 기존 제공자 모델명을 맵에 보존하고 대상 제공자 모델을 복원한다. */
fun Settings.withCloudLlmProvider(next: CloudLlm): Settings {
    val map = cloudLlmModels.toMutableMap()
    val customKey = CloudLlm.CUSTOM.modelKey()
    val customSingle = customLlmModel.trim()
    if (customKey !in map && customSingle.isNotEmpty()) {
        map[customKey] = customSingle
    }
    val currentKey = cloudLlm.modelKey()
    val currentSingle = cloudLlmModel.trim()
    if (currentKey !in map && currentSingle.isNotEmpty()) {
        map[currentKey] = currentSingle
    }
    return copy(
        cloudLlm = next,
        cloudLlmModels = map,
        cloudLlmModel = map[next.modelKey()].orEmpty(),
        customLlmModel = map[customKey].orEmpty(),
    )
}

/** 지정한 클라우드 LLM 제공자의 선택 모델명을 갱신하고 하위 호환 단일 필드를 미러링한다. */
fun Settings.withCloudLlmModel(provider: CloudLlm, model: String): Settings {
    val trimmed = model.trim()
    val map = cloudLlmModels.toMutableMap()
    if (trimmed.isEmpty()) map.remove(provider.modelKey()) else map[provider.modelKey()] = trimmed
    return copy(
        cloudLlmModels = map,
        customLlmModel = if (provider == CloudLlm.CUSTOM) trimmed else customLlmModel,
        cloudLlmModel = if (cloudLlm == provider) trimmed else cloudLlmModel,
    )
}

/** Custom LLM 선택 시에만 엔드포인트 URL·프리셋·추가 헤더 UI를 노출한다. */
fun shouldShowCustomLlmConfig(provider: CloudLlm): Boolean = provider == CloudLlm.CUSTOM

/** 전 제공자 `/models` 조회 가능 여부. */
fun canLoadCloudLlmModels(
    settings: Settings,
    secrets: Set<SecretKey>,
    provider: CloudLlm = settings.cloudLlm,
): Boolean = when (provider) {
    CloudLlm.CUSTOM -> settings.customLlmUrl.isNotBlank()
    else -> provider.secret() in secrets
}

/** 클라우드 모델 요약(설정 메뉴·처리 구성 바로가기용). */
@Composable
fun cloudModelsSummaryText(settings: Settings): String = stringResource(
    R.string.cloud_models_summary,
    stringResource(settings.cloudStt.shortLabel()),
    stringResource(settings.cloudLlm.shortLabel()),
)

/** 자체 서버 요약(설정 메뉴·처리 구성 바로가기용). */
@Composable
fun serversSummaryText(settings: Settings): String {
    val servers = effectiveServers(settings)
    return if (servers.isEmpty()) {
        stringResource(R.string.servers_summary_empty)
    } else {
        stringResource(R.string.servers_summary_count, servers.activeServers().size, servers.size)
    }
}

// --- Custom LLM 프리셋 및 HTTP 헤더 -------------------------------------------

/** OpenCode Go 프리셋(URL + 세션 ID 헤더)을 적용하고 다른 커스텀 헤더는 유지한다. */
fun Settings.applyOpenCodeGoPreset(preset: OpenCodeGoPreset): Settings = copy(
    customLlmUrl = preset.baseUrl,
    customLlmHeaders = upsertCustomHeader(
        customLlmHeaders,
        CustomHeader(name = preset.headerName, value = preset.headerValue),
    ),
)

/** 같은 이름(대소문자 무시) 헤더는 교체하고, 없으면 끝에 추가한다. */
fun upsertCustomHeader(existing: List<CustomHeader>, header: CustomHeader): List<CustomHeader> {
    val target = CustomHeader(name = header.name.trim(), value = header.value.trim())
    val index = existing.indexOfFirst { it.name.equals(target.name, ignoreCase = true) }
    return if (index >= 0) {
        existing.toMutableList().apply { set(index, target) }
    } else {
        existing + target
    }
}

fun updateCustomHeaderAt(existing: List<CustomHeader>, index: Int, header: CustomHeader): List<CustomHeader> {
    if (index !in existing.indices) return existing
    val target = CustomHeader(name = header.name.trim(), value = header.value.trim())
    return existing.toMutableList().apply { set(index, target) }
}

fun removeCustomHeaderAt(existing: List<CustomHeader>, index: Int): List<CustomHeader> {
    if (index !in existing.indices) return existing
    return existing.toMutableList().apply { removeAt(index) }
}

/** 헤더 검증 오류 사유를 사용자 문구로 바꾼다. 헤더 값 원문은 절대 포함하지 않는다. */
@StringRes
fun customHeaderErrorRes(reason: String): Int = when {
    reason.contains("empty", ignoreCase = true) -> R.string.cloud_header_error_empty
    reason.contains("reserved", ignoreCase = true) -> R.string.cloud_header_error_reserved
    reason.contains("value", ignoreCase = true) -> R.string.cloud_header_error_value
    reason.contains("name", ignoreCase = true) -> R.string.cloud_header_error_name
    else -> R.string.cloud_header_error_invalid
}

/** 코어 FFI `validateCustomHeader`로 헤더 이름·값을 검증한다. */
@StringRes
fun validateCustomHeaderError(name: String, value: String): Int? = try {
    validateCustomHeader(name.trim(), value.trim())
    null
} catch (e: CoreException) {
    val reason = if (e is CoreException.Backend) e.reason else e.message.orEmpty()
    customHeaderErrorRes(reason)
}

/** 헤더 목록에서 원문 대신 안전한 요약만 보여 준다(공개된 OpenCode Go 템플릿만 예외). */
fun headerUsesSessionTemplate(value: String): Boolean = value.contains("{{session_id}}")

/** 공개된 OpenCode Go 세션 템플릿(`weft-{{session_id}}`) 여부. 이 값만 UI에서 평문으로 노출한다. */
fun isPublicCustomHeaderValue(value: String, openCodeTemplateValue: String): Boolean =
    value == openCodeTemplateValue

/**
 * 헤더 저장 시 실제 저장 값을 정한다.
 * 기존 헤더 편집 중 입력란이 비어 있으면 기존 값을 유지하고, 새 값이 있으면 교체한다.
 */
fun resolveCustomHeaderSaveValue(initial: CustomHeader?, typedValue: String): String {
    val trimmed = typedValue.trim()
    if (trimmed.isNotEmpty()) return trimmed
    return initial?.value.orEmpty()
}

// --- 다중 자체 서버 프로파일 ---------------------------------------------------

/** 코어 이행 전 스냅샷에서도 구 `serverUrl`을 `default` 프로파일로 일관되게 다룬다. */
fun effectiveServers(settings: Settings): List<ServerProfile> {
    if (settings.servers.isNotEmpty()) return settings.servers
    val url = normalizeServerUrl(settings.serverUrl)
    return if (url.isNotEmpty()) {
        listOf(ServerProfile(id = DEFAULT_SERVER_ID, name = "", url = url, enabled = true))
    } else {
        emptyList()
    }
}

fun normalizeServerUrl(url: String): String = url.trim().trimEnd('/')

fun isValidServerId(id: String): Boolean =
    id.isNotEmpty() && id.all { (it in 'a'..'z') || (it in 'A'..'Z') || (it in '0'..'9') || it == '-' }

fun newServerProfileId(existing: List<ServerProfile>): String {
    val used = existing.map { it.id }.toSet()
    while (true) {
        val candidate = "server-${UUID.randomUUID().toString().replace("-", "").take(8)}"
        if (candidate !in used) return candidate
    }
}

fun ServerProfile.isActive(): Boolean = enabled && url.trim().isNotEmpty()

fun List<ServerProfile>.activeServers(): List<ServerProfile> = filter { it.isActive() }

/** 활성(켜져 있고 주소가 있는) 서버의 1-기반 우선순위 맵. 비활성이거나 주소가 없으면 제외한다. */
fun List<ServerProfile>.activeServerRanks(): Map<String, Int> =
    activeServers().mapIndexed { index, profile -> profile.id to (index + 1) }.toMap()

/** 이름이 비어 있으면 주소의 호스트(필요 시 포트 포함)를 대신 보인다. */
fun ServerProfile.displayLabel(): String {
    val trimmedName = name.trim()
    if (trimmedName.isNotEmpty()) return trimmedName
    val trimmedUrl = url.trim()
    if (trimmedUrl.isNotEmpty()) {
        val parsed = runCatching { URI(trimmedUrl) }.getOrNull()
        val host = parsed?.host
        if (!host.isNullOrEmpty()) {
            return if (parsed.port >= 0) "$host:${parsed.port}" else host
        }
        return trimmedUrl
    }
    return id
}

/** 하위 호환용 `server_url` 미러 값. 첫 활성 프로파일(없으면 첫 프로파일, 비어 있으면 `""`). */
fun mirrorServerUrl(servers: List<ServerProfile>): String =
    (servers.firstOrNull { it.isActive() } ?: servers.firstOrNull())?.url?.let(::normalizeServerUrl).orEmpty()

fun Settings.withServers(servers: List<ServerProfile>): Settings {
    val cleaned = servers.map { it.copy(id = it.id.trim(), name = it.name.trim(), url = normalizeServerUrl(it.url)) }
    return copy(servers = cleaned, serverUrl = mirrorServerUrl(cleaned))
}

fun List<ServerProfile>.updateServer(id: String, change: (ServerProfile) -> ServerProfile): List<ServerProfile> =
    map { if (it.id == id) change(it) else it }

fun List<ServerProfile>.removeServer(id: String): List<ServerProfile> =
    filterNot { it.id == id }

fun List<ServerProfile>.moveServer(id: String, delta: Int): List<ServerProfile> =
    moveItem(id, delta) { it.id }

// --- 3단계 전송 정책과 백엔드 선택지 ------------------------------------------

fun sttBackendChoices(): List<Backend> = listOf(Backend.ON_DEVICE, Backend.CLOUD, Backend.SERVER)

fun llmBackendChoices(): List<Backend> =
    listOf(Backend.ON_DEVICE, Backend.CLOUD, Backend.SERVER, Backend.DISABLED)

fun EgressPolicy.allowsBackend(backend: Backend): Boolean = when (this) {
    EgressPolicy.STANDARD -> true
    EgressPolicy.PRIVATE_ONLY -> backend != Backend.CLOUD && backend != Backend.ACP
    EgressPolicy.DEVICE_ONLY -> backend == Backend.ON_DEVICE || backend == Backend.DISABLED
}

@StringRes
fun EgressPolicy.backendLockReason(backend: Backend): Int? = when {
    this == EgressPolicy.PRIVATE_ONLY && backend == Backend.CLOUD -> R.string.egress_locked_private_only
    this == EgressPolicy.DEVICE_ONLY && backend == Backend.CLOUD -> R.string.egress_locked_device_only_cloud
    this == EgressPolicy.DEVICE_ONLY && backend == Backend.SERVER -> R.string.egress_locked_device_only_server
    else -> null
}

@StringRes
fun EgressPolicy.label(): Int = when (this) {
    EgressPolicy.STANDARD -> R.string.egress_standard
    EgressPolicy.PRIVATE_ONLY -> R.string.egress_private_only
    EgressPolicy.DEVICE_ONLY -> R.string.egress_device_only
}

@StringRes
fun EgressPolicy.hint(): Int = when (this) {
    EgressPolicy.STANDARD -> R.string.egress_standard_hint
    EgressPolicy.PRIVATE_ONLY -> R.string.egress_private_only_hint
    EgressPolicy.DEVICE_ONLY -> R.string.egress_device_only_hint
}

@StringRes
fun EgressPolicy.badgeLabel(): Int = when (this) {
    EgressPolicy.STANDARD -> R.string.egress_standard
    EgressPolicy.PRIVATE_ONLY -> R.string.egress_badge_private_only
    EgressPolicy.DEVICE_ONLY -> R.string.egress_badge_device_only
}

// --- 단계별 Fallback ----------------------------------------------------------

/** 1순위·`Disabled`·중복 항목을 제거하고 사용자가 정한 순서를 유지한다. */
fun cleanFallbacks(primary: Backend, fallbacks: List<Backend>): List<Backend> {
    val out = mutableListOf<Backend>()
    for (backend in fallbacks) {
        if (backend != primary && backend != Backend.DISABLED && backend !in out) out.add(backend)
    }
    return out
}

fun availableFallbacks(primary: Backend, current: List<Backend>): List<Backend> {
    val cleaned = cleanFallbacks(primary, current)
    return sttBackendChoices().filter { it != primary && it !in cleaned }
}

fun List<Backend>.moveFallback(backend: Backend, delta: Int): List<Backend> =
    moveItem(backend, delta) { it }

fun Settings.sttCandidates(): List<Backend> = listOf(stt) + cleanFallbacks(stt, sttFallbacks)

fun Settings.llmCandidates(): List<Backend> =
    if (llm == Backend.DISABLED) {
        listOf(Backend.DISABLED)
    } else {
        listOf(llm) + cleanFallbacks(llm, llmFallbacks)
    }

fun Settings.usesBackend(backend: Backend): Boolean = backend in sttCandidates() || backend in llmCandidates()

fun Settings.usesCloudStt(): Boolean = Backend.CLOUD in sttCandidates()

fun Settings.usesCloudLlm(): Boolean = Backend.CLOUD in llmCandidates()

fun Settings.hasCloudFallback(): Boolean =
    Backend.CLOUD in cleanFallbacks(stt, sttFallbacks) || Backend.CLOUD in cleanFallbacks(llm, llmFallbacks)

private fun <T, K> List<T>.moveItem(key: K, delta: Int, keyOf: (T) -> K): List<T> {
    val from = indexOfFirst { keyOf(it) == key }
    if (from < 0 || delta == 0) return this
    val to = from + delta
    if (to !in indices) return this
    val mutable = toMutableList()
    val item = mutable.removeAt(from)
    mutable.add(to, item)
    return mutable
}

fun cloudLlmComplete(settings: Settings, secrets: Set<SecretKey>): Boolean = when (settings.cloudLlm) {
    CloudLlm.CUSTOM -> settings.customLlmUrl.isNotBlank() && settings.cloudLlmModelFor(CloudLlm.CUSTOM).isNotBlank()
    else -> settings.cloudLlm.secret() in secrets
}

/** 선택된 클라우드 LLM 제공자를 1순위 백엔드와 무관하게 직접 시험할 수 있는지(전송 정책은 준수). */
fun canTestCloudLlm(settings: Settings, secrets: Set<SecretKey>): Boolean =
    settings.egressPolicy.allowsBackend(Backend.CLOUD) && cloudLlmComplete(settings, secrets)

// --- 설정 누락 경고 -----------------------------------------------------------

internal fun onDeviceSttGap(
    modelId: String,
    tinyAsrStatus: TinyAsrStatus?,
    fallback: Boolean,
    ready: (ModelKind) -> Boolean,
): Gap? {
    if (isTinyAsrModelId(modelId) && tinyAsrStatus != null) {
        return when (tinyAsrStatus) {
            TinyAsrStatus.READY -> null
            TinyAsrStatus.MISSING_PACK -> if (fallback) Gap.FALLBACK_STT_MODEL else Gap.STT_MODEL
            TinyAsrStatus.MISSING_VAD -> if (fallback) Gap.FALLBACK_STT_VAD_MODEL else Gap.STT_VAD_MODEL
            TinyAsrStatus.MISSING_LID -> if (fallback) Gap.FALLBACK_STT_LID_MODEL else Gap.STT_LID_MODEL
            TinyAsrStatus.UNSUPPORTED_LANGUAGE ->
                if (fallback) Gap.FALLBACK_STT_LANGUAGE_UNSUPPORTED else Gap.STT_LANGUAGE_UNSUPPORTED
        }
    }
    return if (ready(ModelKind.STT)) null else if (fallback) Gap.FALLBACK_STT_MODEL else Gap.STT_MODEL
}

fun gaps(
    settings: Settings,
    secrets: Set<SecretKey>,
    serverTokens: Set<String> = if (SecretKey.SERVER_TOKEN in secrets) setOf(DEFAULT_SERVER_ID) else emptySet(),
    tinyAsrStatus: TinyAsrStatus? = null,
    ready: (ModelKind) -> Boolean,
): List<Gap> = buildList {
    val policy = settings.egressPolicy
    val allServers = effectiveServers(settings)
    val activeServers = allServers.activeServers()
    val hasActiveWithToken = activeServers.any { it.id in serverTokens }

    val sttAllowed = settings.sttCandidates().any { policy.allowsBackend(it) }
    val llmDisabled = settings.llm == Backend.DISABLED
    val llmAllowed = llmDisabled || settings.llmCandidates().any { policy.allowsBackend(it) }

    if (!sttAllowed) {
        add(Gap.STT_BLOCKED_BY_POLICY)
    } else if (policy.allowsBackend(settings.stt)) {
        when (settings.stt) {
            Backend.ON_DEVICE -> onDeviceSttGap(settings.onDeviceSttModel, tinyAsrStatus, fallback = false, ready)?.let(::add)
            Backend.CLOUD -> if (settings.cloudStt.secret() !in secrets) add(Gap.STT_KEY)
            Backend.SERVER -> when {
                allServers.isEmpty() -> add(Gap.SERVER_ADDRESS)
                activeServers.isEmpty() -> add(Gap.SERVER_NONE_ACTIVE)
                !hasActiveWithToken -> add(Gap.SERVER_TOKEN)
            }
            Backend.DISABLED, Backend.ACP -> Unit
        }
    }

    if (!llmDisabled) {
        if (!llmAllowed) {
            add(Gap.LLM_BLOCKED_BY_POLICY)
        } else if (policy.allowsBackend(settings.llm)) {
            when (settings.llm) {
                Backend.ON_DEVICE -> if (!ready(ModelKind.LLM)) add(Gap.LLM_MODEL)
                Backend.CLOUD -> when (settings.cloudLlm) {
                    // 직접 입력한 주소는 키가 없어도 된다.
                    CloudLlm.CUSTOM ->
                        if (settings.customLlmUrl.isBlank() || settings.cloudLlmModelFor(CloudLlm.CUSTOM).isBlank()) add(Gap.LLM_ADDRESS)
                    else -> if (settings.cloudLlm.secret() !in secrets) add(Gap.LLM_KEY)
                }
                // 전사도 서버면 위에서 이미 알렸다.
                Backend.SERVER -> if (settings.stt != Backend.SERVER && !hasActiveWithToken) {
                    add(Gap.LLM_SERVER)
                }
                Backend.DISABLED, Backend.ACP -> Unit
            }
        }
    }

    var addedFallbackServer = false
    for (fallback in cleanFallbacks(settings.stt, settings.sttFallbacks)) {
        if (!policy.allowsBackend(fallback)) continue
        when (fallback) {
            Backend.ON_DEVICE -> onDeviceSttGap(settings.onDeviceSttModel, tinyAsrStatus, fallback = true, ready)?.let(::add)
            Backend.CLOUD -> if (settings.cloudStt.secret() !in secrets) add(Gap.FALLBACK_STT_KEY)
            Backend.SERVER -> if (!hasActiveWithToken && !addedFallbackServer) {
                add(Gap.FALLBACK_SERVER)
                addedFallbackServer = true
            }
            Backend.DISABLED, Backend.ACP -> Unit
        }
    }
    if (!llmDisabled) {
        for (fallback in cleanFallbacks(settings.llm, settings.llmFallbacks)) {
            if (!policy.allowsBackend(fallback)) continue
            when (fallback) {
                Backend.ON_DEVICE -> if (!ready(ModelKind.LLM)) add(Gap.FALLBACK_LLM_MODEL)
                Backend.CLOUD -> if (!cloudLlmComplete(settings, secrets)) {
                    add(if (settings.cloudLlm == CloudLlm.CUSTOM) Gap.FALLBACK_LLM_ADDRESS else Gap.FALLBACK_LLM_KEY)
                }
                Backend.SERVER -> if (!hasActiveWithToken && !addedFallbackServer) {
                    add(Gap.FALLBACK_SERVER)
                    addedFallbackServer = true
                }
                Backend.DISABLED, Backend.ACP -> Unit
            }
        }
    }

    if (policy.allowsBackend(Backend.SERVER) &&
        settings.usesBackend(Backend.SERVER) &&
        hasActiveWithToken &&
        activeServers.any { it.id !in serverTokens }
    ) {
        add(Gap.SERVER_PARTIAL_TOKEN)
    }
}

fun ModelManager.isReady(
    kind: ModelKind,
    id: String,
    states: Map<String, ModelState>,
    speechLanguage: String = "",
): Boolean = when {
    kind == ModelKind.STT && isTinyAsrModelId(id) ->
        tinyAsrStatus(speechLanguage, states) == TinyAsrStatus.READY
    kind == ModelKind.STT && id in KNOWN_PLATFORM_STT_IDS ->
        states[id] == ModelState.Ready
    else -> models.chosen(kind, id)?.let { states[it.id] } == ModelState.Ready
}

/** 불러온 모델 목록. 서버가 알려 주지 않아도 지금 쓰는 모델은 고를 수 있어야 한다. */
fun modelChoices(current: String, found: List<String>): List<String> =
    (listOf(current) + found).filter { it.isNotBlank() }.distinct()

/** 값이 있는 비밀. 키를 바꾸면 코어가 대기열을 다시 시작하므로 그때 다시 읽는다. */
@Composable
fun rememberSecrets(): LoadModel<Set<SecretKey>> {
    val data = LocalUi.current.data
    return rememberLoad("secrets") {
        data.watch(Topic.JOBS) { SecretKey.entries.filter { hasSecret(it) }.toSet() }
    }
}

/** 등록된 자체 서버 프로파일 중 토큰이 저장된 ID 집합. 읽기 전에는 null이다. */
@Composable
fun rememberServerTokens(servers: List<ServerProfile>): Set<String>? {
    val data = LocalUi.current.data
    val ids = remember(servers) { servers.map { it.id }.filter(::isValidServerId).distinct().sorted() }
    val tokens by produceState<Set<String>?>(initialValue = null, key1 = ids) {
        if (ids.isEmpty()) {
            value = emptySet()
            return@produceState
        }
        try {
            data.watch(Topic.JOBS) {
                ids.filter { hasServerToken(it) }.toSet()
            }.collect { value = it }
        } catch (_: CoreException) {
            value = null
        }
    }
    return tokens
}

@Composable
fun rememberGaps(): List<Gap> {
    val ui = LocalUi.current
    val settings by ui.data.settings.collectAsStateWithLifecycle()
    val states by ui.services.models.states.collectAsStateWithLifecycle()
    // 다 읽기 전에는 없다고 말하지 않는다.
    val secrets = rememberSecrets().valueOrNull() ?: return emptyList()
    val serverTokens = rememberServerTokens(effectiveServers(settings)) ?: return emptyList()
    val tinyAsr = remember(settings.speechLanguage, states) {
        tinyAsrStatus(settings.speechLanguage, states)
    }
    return remember(settings, states, secrets, serverTokens, tinyAsr) {
        val sttId = effectiveOnDeviceSttId(ui.services.models.models, settings.onDeviceSttModel, states)
        val effectiveSettings = if (sttId == settings.onDeviceSttModel) {
            settings
        } else {
            settings.copy(onDeviceSttModel = sttId)
        }
        gaps(effectiveSettings, secrets, serverTokens, tinyAsrStatus = tinyAsr) { kind ->
            val id = if (kind == ModelKind.STT) sttId else settings.onDeviceLlmModel
            ui.services.models.isReady(kind, id, states, settings.speechLanguage)
        }
    }
}

// --- 입력 검증 ----------------------------------------------------------------

enum class UrlCheck { OK, EMPTY, INVALID, INSECURE }

/** 서버와 LLM 주소. `http`는 쓸 수 있지만 경고한다. */
fun checkUrl(input: String): UrlCheck {
    val url = input.trim()
    if (url.isEmpty()) return UrlCheck.EMPTY
    val parsed = runCatching { URI(url) }.getOrNull()
    return when {
        parsed?.host.isNullOrEmpty() || parsed.rawUserInfo != null -> UrlCheck.INVALID
        parsed.scheme.equals("https", ignoreCase = true) -> UrlCheck.OK
        parsed.scheme.equals("http", ignoreCase = true) -> UrlCheck.INSECURE
        else -> UrlCheck.INVALID
    }
}

/** 100만 토큰당 달러. 쉼표 소수점도 받는다. */
fun parsePrice(input: String): Double? =
    input.trim().replace(',', '.').toDoubleOrNull()?.takeIf { it.isFinite() && it >= 0 }
