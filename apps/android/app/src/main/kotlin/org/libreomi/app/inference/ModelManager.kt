package org.libreomi.app.inference

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import uniffi.libreomi.CancelHandle
import uniffi.libreomi.InferenceFailure
import uniffi.libreomi.LocalLlmReply
import uniffi.libreomi.LocalLlmRequest
import uniffi.libreomi.OnDevice
import uniffi.libreomi.SttSinkHandle
import uniffi.libreomi.SttStream

enum class ModelKind { STT, LLM }

/** 고를 수 있는 온디바이스 모델. 이름은 제품명이라 번역하지 않는다. */
data class ModelInfo(
    val id: String,
    val kind: ModelKind,
    val name: String,
    val downloadBytes: Long,
    /** 기본으로 권하는 모델. */
    val recommended: Boolean,
)

sealed interface ModelState {
    data object Missing : ModelState
    data class Downloading(val received: Long, val total: Long) : ModelState

    /** 해시 확인과 압축 풀기. */
    data object Installing : ModelState
    data object Ready : ModelState
    data class Failed(val reason: ModelFailure) : ModelState
}

enum class ModelFailure { NETWORK, NO_SPACE, CORRUPT, STORAGE }

interface ModelManager {
    val models: List<ModelInfo>

    /** 모델 ID마다의 상태. */
    val states: StateFlow<Map<String, ModelState>>

    /** 화면을 떠나도 이어진다. 끊긴 내려받기는 받은 곳부터 잇는다. */
    fun download(id: String)
    fun cancel(id: String)
    fun delete(id: String)
}

object NoModels : ModelManager {
    override val models = emptyList<ModelInfo>()
    override val states = MutableStateFlow(emptyMap<String, ModelState>())
    override fun download(id: String) = Unit
    override fun cancel(id: String) = Unit
    override fun delete(id: String) = Unit
}

object NoInference : OnDevice {
    override fun openStt(model: String, language: String, sink: SttSinkHandle): SttStream =
        throw InferenceFailure.ModelMissing()

    override fun complete(model: String, request: LocalLlmRequest, cancel: CancelHandle): LocalLlmReply =
        throw InferenceFailure.ModelMissing()

    override fun maxInputChars(model: String) = 4_000u
    override fun hasLlm(model: String) = false
}
