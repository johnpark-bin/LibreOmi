package org.libreomi.app.inference

import java.io.File

/** 받을 파일 하나. 주소, 크기, 해시의 출처는 docs/13-model-selection.md §7.1이다. */
class RemoteFile(
    val url: String,
    val bytes: Long,
    val sha256: String,
    /** tar.bz2에서 꺼낼 항목의 경로와 크기. 비어 있으면 받은 파일을 그대로 쓴다. */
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

val VAD = RemoteFile(
    "$SHERPA/silero_vad.onnx",
    643_854,
    "9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6",
)

val CATALOG = listOf(
    CatalogModel(
        id = "nemotron-3.5-streaming-560ms",
        kind = ModelKind.STT,
        name = "Nemotron 3.5 ASR Streaming 0.6B",
        recommended = true,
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
