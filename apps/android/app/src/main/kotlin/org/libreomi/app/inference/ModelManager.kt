package org.libreomi.app.inference

import kotlinx.coroutines.flow.StateFlow

enum class ModelKind { STT, LLM, DIARIZATION }

/** 고를 수 있는 온디바이스 모델. 이름은 제품명이라 번역하지 않는다. */
data class ModelInfo(
    val id: String,
    val kind: ModelKind,
    val name: String,
    val downloadBytes: Long,
    /** 기본으로 권하는 모델. */
    val recommended: Boolean,
    /** 실행 시 예상 메모리(바이트). LLM은 GPU 기준이며 0이면 미지정. */
    val memoryBytes: Long = 0L,
    /** LLM을 CPU로 돌릴 때의 예상 메모리(바이트). */
    val cpuMemoryBytes: Long = memoryBytes,
    /** 고RAM 모델(예: Qwen3-ASR 0.6B, Whisper turbo, 대형 GGUF) 경고 배너 여부. */
    val highMemoryWarning: Boolean = false,
)

sealed interface ModelState {
    data object Missing : ModelState
    data class Downloading(val received: Long, val total: Long) : ModelState

    /** 해시 확인과 압축 풀기. */
    data object Installing : ModelState
    data object Ready : ModelState
    data class Failed(val reason: ModelFailure) : ModelState
}

enum class ModelFailure { NETWORK, TLS, NO_SPACE, CORRUPT, STORAGE }

interface ModelManager {
    val models: List<ModelInfo>

    /** 코어 내장 Telegram TinyASR 언어팩·보조 파일. 플랫폼 `models`와는 분리한다. */
    val tinyAsrPacks: List<ModelInfo> get() = emptyList()

    /** 공용 화자 구분 모델(`pyannote-segmentation-3.0` + 임베딩). 플랫폼 `models`와는 분리한다. */
    val diarizationModels: List<ModelInfo> get() = emptyList()

    /** 모델 ID마다의 상태. */
    val states: StateFlow<Map<String, ModelState>>

    /** 이 버전의 목록에 없는 모델 폴더와 그 크기. `delete`로 지운다. */
    val orphans: StateFlow<Map<String, Long>>

    /** 화면을 떠나도 이어진다. 끊긴 내려받기는 받은 곳부터 잇는다. */
    fun download(id: String)
    fun cancel(id: String)
    fun delete(id: String)
}
