package org.libreomi.app.inference

import kotlinx.coroutines.flow.StateFlow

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

    /** 코어 내장 Telegram TinyASR 언어팩·보조 파일. 플랫폼 `models`와는 분리한다. */
    val tinyAsrPacks: List<ModelInfo> get() = emptyList()

    /** 모델 ID마다의 상태. */
    val states: StateFlow<Map<String, ModelState>>

    /** 이 버전의 목록에 없는 모델 폴더와 그 크기. `delete`로 지운다. */
    val orphans: StateFlow<Map<String, Long>>

    /** 화면을 떠나도 이어진다. 끊긴 내려받기는 받은 곳부터 잇는다. */
    fun download(id: String)
    fun cancel(id: String)
    fun delete(id: String)
}
