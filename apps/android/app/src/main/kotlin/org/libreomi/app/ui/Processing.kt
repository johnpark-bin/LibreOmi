package org.libreomi.app.ui

import androidx.annotation.StringRes
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import org.libreomi.app.R
import org.libreomi.app.inference.ModelInfo
import org.libreomi.app.inference.ModelKind
import org.libreomi.app.inference.ModelManager
import org.libreomi.app.inference.ModelState
import uniffi.libreomi.Backend
import uniffi.libreomi.CloudLlm
import uniffi.libreomi.CloudStt
import uniffi.libreomi.SecretKey
import uniffi.libreomi.Settings
import uniffi.libreomi.Topic

/** 고른 구성에 아직 없는 것. 전사를 막는 것과 요약·답변만 막는 것을 나눈다. */
enum class Gap(@param:StringRes val text: Int, val blocksSpeech: Boolean) {
    STT_MODEL(R.string.failure_no_stt_model, true),
    STT_KEY(R.string.gap_stt_key, true),
    SERVER_ADDRESS(R.string.failure_no_address, true),
    SERVER_TOKEN(R.string.failure_no_token, true),
    LLM_MODEL(R.string.failure_no_llm_model, false),
    LLM_KEY(R.string.gap_llm_key, false),
    LLM_ADDRESS(R.string.gap_llm_address, false),
    LLM_SERVER(R.string.gap_llm_server, false),
}

/** 고른 모델. 고르지 않았으면 플랫폼이 쓰는 권장 모델이다. */
fun List<ModelInfo>.chosen(kind: ModelKind, id: String): ModelInfo? =
    find { it.kind == kind && it.id == id } ?: find { it.kind == kind && it.recommended }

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

fun gaps(settings: Settings, secrets: Set<SecretKey>, ready: (ModelKind) -> Boolean): List<Gap> = buildList {
    when (settings.stt) {
        Backend.ON_DEVICE -> if (!ready(ModelKind.STT)) add(Gap.STT_MODEL)
        Backend.CLOUD -> if (settings.cloudStt.secret() !in secrets) add(Gap.STT_KEY)
        Backend.SERVER -> {
            if (settings.serverUrl.isBlank()) add(Gap.SERVER_ADDRESS)
            if (SecretKey.SERVER_TOKEN !in secrets) add(Gap.SERVER_TOKEN)
        }
    }
    when (settings.llm) {
        Backend.ON_DEVICE -> if (!ready(ModelKind.LLM)) add(Gap.LLM_MODEL)
        Backend.CLOUD -> when (settings.cloudLlm) {
            // 직접 입력한 주소는 키가 없어도 된다.
            CloudLlm.CUSTOM ->
                if (settings.customLlmUrl.isBlank() || settings.customLlmModel.isBlank()) add(Gap.LLM_ADDRESS)
            else -> if (settings.cloudLlm.secret() !in secrets) add(Gap.LLM_KEY)
        }
        // 전사도 서버면 위에서 이미 알렸다.
        Backend.SERVER -> if (settings.stt != Backend.SERVER &&
            (settings.serverUrl.isBlank() || SecretKey.SERVER_TOKEN !in secrets)
        ) {
            add(Gap.LLM_SERVER)
        }
    }
}

fun ModelManager.isReady(kind: ModelKind, id: String, states: Map<String, ModelState>): Boolean =
    models.chosen(kind, id)?.let { states[it.id] } == ModelState.Ready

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

@Composable
fun rememberGaps(): List<Gap> {
    val ui = LocalUi.current
    val settings by ui.data.settings.collectAsStateWithLifecycle()
    val states by ui.services.models.states.collectAsStateWithLifecycle()
    // 다 읽기 전에는 없다고 말하지 않는다.
    val secrets = rememberSecrets().valueOrNull() ?: return emptyList()
    return remember(settings, states, secrets) {
        gaps(settings, secrets) { kind ->
            val id = if (kind == ModelKind.STT) settings.onDeviceSttModel else settings.onDeviceLlmModel
            ui.services.models.isReady(kind, id, states)
        }
    }
}

// --- 입력 검증 ----------------------------------------------------------------

enum class UrlCheck { OK, EMPTY, INVALID, INSECURE }

/** 서버와 LLM 주소. `http`는 쓸 수 있지만 경고한다. */
fun checkUrl(input: String): UrlCheck {
    val url = input.trim()
    if (url.isEmpty()) return UrlCheck.EMPTY
    val parsed = runCatching { java.net.URI(url) }.getOrNull()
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
