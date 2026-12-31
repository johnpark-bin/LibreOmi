package org.libreomi.app.inference

import java.io.File

/** 받을 파일 하나. 주소, 크기, 해시의 출처는 docs/13-model-selection.md §7.1이다. */
class RemoteFile(
    val url: String,
    val bytes: Long,
    val sha256: String,
    /**
     * 압축에서 꺼낼 항목의 경로와 크기.
     * - `.tar.bz2`: 꺼낼 항목 경로 → 크기
     * - 단일 `.gz`: 설치 파일 이름 → 압축 해제 뒤 크기 (1건)
     * - 비어 있으면 받은 파일을 그대로 쓴다.
     */
    val unpack: Map<String, Long> = emptyMap(),
) {
    /** 설치되는 파일의 이름과 크기. */
    val installs: Map<String, Long>
        get() = if (unpack.isEmpty()) mapOf(baseName(url) to bytes) else unpack.mapKeys { baseName(it.key) }
}

class CatalogModel(
    val id: String,
    val kind: ModelKind,
    val name: String,
    val recommended: Boolean,
    val files: List<RemoteFile>,
    /** 읽기 전에 비어 있어야 하는 메모리. LLM은 GPU에서 돌릴 때의 값이다. */
    val memoryBytes: Long,
    /** LLM을 CPU로 돌릴 때 비어 있어야 하는 메모리. */
    val cpuMemoryBytes: Long = memoryBytes,
) {
    val info get() = ModelInfo(id, kind, name, downloadBytes, recommended)
    val downloadBytes get() = files.sumOf { it.bytes }
    val installs get() = files.flatMap { it.installs.entries }.associate { it.toPair() }

    /** 모든 파일이 제 크기로 있으면 설치된 폴더, 아니면 `null`. */
    fun installedIn(root: File): File? =
        root.resolve(id).takeIf { dir -> installs.all { (name, bytes) -> dir.resolve(name).length() == bytes } }
}

private fun baseName(path: String) = path.substringAfterLast('/')

private const val SHERPA = "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models"
private const val NEMOTRON = "sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-560ms-int8-2026-06-11"
private const val LITERT = "https://huggingface.co/litert-community"
private const val TINYASR =
    "https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models"

/** 코어 내장 Telegram TinyASR을 `onDeviceSttModel`에서 고를 때 쓰는 ID. */
const val TINYASR_MODEL_ID = "tinyasr"
const val TINYASR_KO_ID = "tinyasr-ko"
const val TINYASR_EN_ID = "tinyasr-en"
const val TINYASR_JA_ID = "tinyasr-ja"
const val TINYASR_ZH_ID = "tinyasr-zh"
const val TINYASR_LID_ID = "tinyasr-lid"
const val TINYASR_VAD_ID = "tinyasr-vad"
const val NEMOTRON_MODEL_ID = "nemotron-3.5-streaming-560ms"

/** 1차 지원 TinyASR 언어팩(표시 순서). */
val TINYASR_LANGUAGE_PACK_IDS: Map<String, String> = linkedMapOf(
    "ko" to TINYASR_KO_ID,
    "en" to TINYASR_EN_ID,
    "ja" to TINYASR_JA_ID,
    "zh" to TINYASR_ZH_ID,
)

val TINYASR_AUX_IDS: Set<String> = setOf(TINYASR_LID_ID, TINYASR_VAD_ID)

fun isTinyAsrModelId(id: String): Boolean =
    id.trim().let { it == TINYASR_MODEL_ID || it.startsWith("tinyasr-") }

fun normalizeSpeechLanguage(raw: String): String =
    raw.trim().lowercase().substringBefore('-').substringBefore('_')

/** `speech_language`에 맞는 TinyASR 언어팩 ID. 미지원 언어이면 `null`. */
fun tinyAsrPackIdForLanguage(language: String): String? = when (normalizeSpeechLanguage(language)) {
    "ko" -> TINYASR_KO_ID
    "en", "ru", "uk" -> TINYASR_EN_ID
    "ja" -> TINYASR_JA_ID
    "zh" -> TINYASR_ZH_ID
    else -> null
}

/** 코어 `tinyasr.rs`의 `resolve_selection`과 같은 준비 상태 판정. */
enum class TinyAsrStatus {
    READY,
    MISSING_PACK,
    MISSING_VAD,
    MISSING_LID,
    UNSUPPORTED_LANGUAGE,
}

fun tinyAsrStatus(speechLanguage: String, states: Map<String, ModelState>): TinyAsrStatus {
    val readyPacks = TINYASR_LANGUAGE_PACK_IDS.values.filter { states[it] == ModelState.Ready }
    val hasVad = states[TINYASR_VAD_ID] == ModelState.Ready
    val hasLid = states[TINYASR_LID_ID] == ModelState.Ready
    val lang = normalizeSpeechLanguage(speechLanguage)
    if (lang.isNotEmpty()) {
        val needed = tinyAsrPackIdForLanguage(lang) ?: return TinyAsrStatus.UNSUPPORTED_LANGUAGE
        if (states[needed] != ModelState.Ready) return TinyAsrStatus.MISSING_PACK
        if (!hasVad) return TinyAsrStatus.MISSING_VAD
        return TinyAsrStatus.READY
    }
    if (readyPacks.isEmpty()) return TinyAsrStatus.MISSING_PACK
    if (!hasVad) return TinyAsrStatus.MISSING_VAD
    if (readyPacks.size >= 2 && !hasLid) return TinyAsrStatus.MISSING_LID
    return TinyAsrStatus.READY
}

/**
 * TinyASR 언어팩을 받을 때 함께 필요한 보조 파일(미설치·미진행 항목만).
 * - 모든 언어팩: `tinyasr-vad`
 * - 자동 감지(`""`)이고 설치(예정 포함) 언어팩이 2개 이상: `tinyasr-lid`
 */
fun requiredTinyAsrExtras(
    packId: String,
    states: Map<String, ModelState>,
    speechLanguage: String,
): List<String> {
    if (packId !in TINYASR_LANGUAGE_PACK_IDS.values) return emptyList()
    fun pendingOrReady(id: String) = when (states[id]) {
        ModelState.Ready, ModelState.Installing, is ModelState.Downloading -> true
        else -> false
    }
    return buildList {
        if (!pendingOrReady(TINYASR_VAD_ID)) add(TINYASR_VAD_ID)
        val activePackCount = TINYASR_LANGUAGE_PACK_IDS.values.count { it == packId || pendingOrReady(it) }
        if (normalizeSpeechLanguage(speechLanguage).isEmpty() && activePackCount >= 2 && !pendingOrReady(TINYASR_LID_ID)) {
            add(TINYASR_LID_ID)
        }
    }
}

/**
 * 코어 내장 Telegram TinyASR 팩 목록(OP-51, docs/13-model-selection.md §7.1).
 * `LocalInference`(sherpa-onnx)가 `.tzf` 폴더를 잘못 열지 않도록 `CATALOG`와 분리해 둔다.
 * 내려받기·삭제·상태 조회·고아 정리는 `DOWNLOAD_CATALOG`를 통해 `ModelDownloads`가 함께 맡는다.
 */
val TINYASR_CATALOG = listOf(
    tinyAsrPack(
        id = TINYASR_KO_ID,
        name = "TinyASR Korean",
        file = "ko.tzf",
        gzBytes = 37_771_646,
        unpackedBytes = 42_241_406,
        sha256 = "90628502ceb88b0d06f7d47a0d01f2a2c5be7ff5df940050c8a58837396a24f0",
        memoryBytes = 120_000_000,
    ),
    tinyAsrPack(
        id = TINYASR_EN_ID,
        name = "TinyASR English (en-ru-uk)",
        file = "en-ru-uk.tzf",
        gzBytes = 33_400_935,
        unpackedBytes = 38_257_705,
        sha256 = "5215d4e6c90b9c119f1267862d83833ba5b6ea9c28c5df4ebefe4265e26f2f53",
        memoryBytes = 120_000_000,
    ),
    tinyAsrPack(
        id = TINYASR_JA_ID,
        name = "TinyASR Japanese",
        file = "ja.tzf",
        gzBytes = 38_764_152,
        unpackedBytes = 43_302_166,
        sha256 = "a45ae9ceefd835f445129186d305162ee40a2c7603b2c8bd762e4a51cbb303d7",
        memoryBytes = 120_000_000,
    ),
    tinyAsrPack(
        id = TINYASR_ZH_ID,
        name = "TinyASR Chinese",
        file = "zh.tzf",
        gzBytes = 37_248_428,
        unpackedBytes = 49_852_403,
        sha256 = "533cd1ccf30fc6f4e0308dfa81f80f0323bacc51a927c1850a24e7a8e176bb59",
        memoryBytes = 120_000_000,
    ),
    tinyAsrPack(
        id = TINYASR_LID_ID,
        name = "TinyLID (Language ID)",
        file = "tinylid.bin",
        gzBytes = 3_877_996,
        unpackedBytes = 4_443_098,
        sha256 = "40237963d6012b31ac8a62a3efe887f0a1a1a07ed6dd99bf0b3e48b739029876",
        memoryBytes = 40_000_000,
    ),
    tinyAsrPack(
        id = TINYASR_VAD_ID,
        name = "Silero VAD (TinyASR)",
        file = "silero_vad.onnx",
        gzBytes = 1_936_861,
        unpackedBytes = 2_204_103,
        sha256 = "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13",
        memoryBytes = 16_000_000,
    ),
)

private fun tinyAsrPack(
    id: String,
    name: String,
    file: String,
    gzBytes: Long,
    unpackedBytes: Long,
    sha256: String,
    memoryBytes: Long,
) = CatalogModel(
    id = id,
    kind = ModelKind.STT,
    name = name,
    recommended = false,
    files = listOf(
        RemoteFile(
            url = "$TINYASR/$file.gz",
            bytes = gzBytes,
            sha256 = sha256,
            unpack = mapOf(file to unpackedBytes),
        ),
    ),
    memoryBytes = memoryBytes,
)

val VAD = RemoteFile(
    "$SHERPA/silero_vad.onnx",
    643_854,
    "9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6",
)

val CATALOG = listOf(
    CatalogModel(
        id = NEMOTRON_MODEL_ID,
        kind = ModelKind.STT,
        name = "Nemotron 3.5 ASR Streaming 0.6B",
        recommended = false,
        files = listOf(
            RemoteFile(
                "$SHERPA/$NEMOTRON.tar.bz2",
                475_271_763,
                "c6bf5e0df765f9d5b43bc9e0536d4b4b3e7d40bdf5ecf13e45f134c51c05ae3a",
                mapOf(
                    "$NEMOTRON/encoder.int8.onnx" to 657_601_403,
                    "$NEMOTRON/decoder.int8.onnx" to 14_978_075,
                    "$NEMOTRON/joiner.int8.onnx" to 9_504_438,
                    "$NEMOTRON/tokens.txt" to 131_440,
                ),
            ),
            VAD,
        ),
        // 폰에서는 재지 않았다. 가중치 크기에 여유를 더한 값이다.
        memoryBytes = 900_000_000,
    ),
    CatalogModel(
        id = "gemma-4-e2b",
        kind = ModelKind.LLM,
        name = "Gemma 4 E2B",
        recommended = true,
        files = listOf(
            RemoteFile(
                "$LITERT/gemma-4-E2B-it-litert-lm/resolve/c6a1202a829ddd234650c1adaebfa7215c935c8b/gemma-4-E2B-it.litertlm",
                2_481_831_936,
                "3bbd6af6e175fec302cf1a0ebbbf13a0dd15a446215e20abec980042d9f27415",
            ),
        ),
        memoryBytes = 676_000_000,
        cpuMemoryBytes = 1_733_000_000,
    ),
    CatalogModel(
        id = "gemma-4-e4b",
        kind = ModelKind.LLM,
        name = "Gemma 4 E4B",
        recommended = false,
        files = listOf(
            RemoteFile(
                "$LITERT/gemma-4-E4B-it-litert-lm/resolve/b36a48015f01c40eb6f973fc4dd3b7e67d1f734e/gemma-4-E4B-it.litertlm",
                3_486_040_064,
                "5fe10535721076d52470ace26f54952b1648fbbaf5e56f707e5432a74dc5bd1d",
            ),
        ),
        memoryBytes = 710_000_000,
        cpuMemoryBytes = 3_283_000_000,
    ),
)

/**
 * `ModelDownloads`가 내려받기·삭제·상태 조회·고아 정리 시 관리하는 전체 목록.
 * `LocalInference`는 계속 `CATALOG`만 읽어 `.tzf` 폴더를 잘못 열지 않는다.
 */
val DOWNLOAD_CATALOG: List<CatalogModel> = CATALOG + TINYASR_CATALOG
