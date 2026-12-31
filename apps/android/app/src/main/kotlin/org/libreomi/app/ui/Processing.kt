package org.libreomi.app.ui

import androidx.annotation.StringRes
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import java.net.URI
import java.util.UUID
import org.libreomi.app.R
import org.libreomi.app.inference.ModelInfo
import org.libreomi.app.inference.ModelKind
import org.libreomi.app.inference.ModelManager
import org.libreomi.app.inference.ModelState
import org.libreomi.app.inference.TINYASR_EN_ID
import org.libreomi.app.inference.TINYASR_JA_ID
import org.libreomi.app.inference.TINYASR_KO_ID
import org.libreomi.app.inference.TINYASR_LANGUAGE_PACK_IDS
import org.libreomi.app.inference.TINYASR_LID_ID
import org.libreomi.app.inference.TINYASR_MODEL_ID
import org.libreomi.app.inference.TINYASR_VAD_ID
import org.libreomi.app.inference.TINYASR_ZH_ID
import org.libreomi.app.inference.TinyAsrStatus
import org.libreomi.app.inference.isTinyAsrModelId
import org.libreomi.app.inference.tinyAsrStatus
import uniffi.weft.Backend
import uniffi.weft.CloudLlm
import uniffi.weft.CloudStt
import uniffi.weft.CoreException
import uniffi.weft.EgressPolicy
import uniffi.weft.SecretKey
import uniffi.weft.ServerProfile
import uniffi.weft.Settings
import uniffi.weft.Topic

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

/** 현재 `onDeviceSttModel`이 UI에서 가리키는 실효 모델 ID(`tinyasr` 또는 플랫폼 모델 ID). */
fun effectiveOnDeviceSttId(platformModels: List<ModelInfo>, id: String): String =
    if (isTinyAsrModelId(id)) TINYASR_MODEL_ID else platformModels.chosen(ModelKind.STT, id)?.id ?: id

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

fun CloudStt.secret(): SecretKey = when (this) {
    CloudStt.GEMINI -> SecretKey.GEMINI
    CloudStt.DEEPGRAM -> SecretKey.DEEPGRAM
}

fun CloudLlm.secret(): SecretKey = when (this) {
    CloudLlm.GEMINI -> SecretKey.GEMINI
    CloudLlm.OPEN_AI -> SecretKey.OPEN_AI
    CloudLlm.ANTHROPIC -> SecretKey.ANTHROPIC
    CloudLlm.CUSTOM -> SecretKey.CUSTOM_LLM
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
    EgressPolicy.PRIVATE_ONLY -> backend != Backend.CLOUD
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
    CloudLlm.CUSTOM -> settings.customLlmUrl.isNotBlank() && settings.customLlmModel.isNotBlank()
    else -> settings.cloudLlm.secret() in secrets
}

// --- 설정 누락 경고 -----------------------------------------------------------

private fun onDeviceSttGap(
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
            Backend.DISABLED -> Unit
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
                        if (settings.customLlmUrl.isBlank() || settings.customLlmModel.isBlank()) add(Gap.LLM_ADDRESS)
                    else -> if (settings.cloudLlm.secret() !in secrets) add(Gap.LLM_KEY)
                }
                // 전사도 서버면 위에서 이미 알렸다.
                Backend.SERVER -> if (settings.stt != Backend.SERVER && !hasActiveWithToken) {
                    add(Gap.LLM_SERVER)
                }
                Backend.DISABLED -> Unit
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
            Backend.DISABLED -> Unit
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
                Backend.DISABLED -> Unit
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
): Boolean = if (kind == ModelKind.STT && isTinyAsrModelId(id)) {
    tinyAsrStatus(speechLanguage, states) == TinyAsrStatus.READY
} else {
    models.chosen(kind, id)?.let { states[it.id] } == ModelState.Ready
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
        gaps(settings, secrets, serverTokens, tinyAsrStatus = tinyAsr) { kind ->
            val id = if (kind == ModelKind.STT) settings.onDeviceSttModel else settings.onDeviceLlmModel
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
