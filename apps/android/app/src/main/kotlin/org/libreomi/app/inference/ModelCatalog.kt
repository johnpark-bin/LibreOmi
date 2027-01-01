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
    /** 압축이 없는 파일을 설치 폴더 내 하위 경로(예: `"tokenizer/vocab.json"`)에 둘 때 지정한다. */
    val installPath: String? = null,
) {
    /** 설치되는 파일의 이름(또는 상대 경로)과 크기. */
    val installs: Map<String, Long>
        get() = if (unpack.isEmpty()) {
            mapOf((installPath ?: baseName(url)) to bytes)
        } else {
            unpack.mapKeys { baseName(it.key) }
        }
}

enum class SttEngine {
    ONLINE_NEMOTRON,
    OFFLINE_COHERE,
    OFFLINE_SENSE_VOICE,
    OFFLINE_QWEN3_ASR,
    OFFLINE_WHISPER,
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
    /** STT 추론 엔진 구분. LLM과 기존 호출부 호환을 위해 기본값은 `ONLINE_NEMOTRON`이다. */
    val sttEngine: SttEngine = SttEngine.ONLINE_NEMOTRON,
    /** `true`이면 자동 언어 감지 없이 명시적 전사 언어 코드가 필요하다. */
    val requiresExplicitLanguage: Boolean = false,
    /** 고RAM 모델(예: Qwen3-ASR 0.6B ~1.9GB, Whisper turbo ~1.7GB) 안내 플래그. */
    val highMemoryWarning: Boolean = false,
) {
    val info get() = ModelInfo(id, kind, name, downloadBytes, recommended, memoryBytes, cpuMemoryBytes, highMemoryWarning)
    val downloadBytes get() = files.sumOf { it.bytes }
    val installs get() = files.flatMap { it.installs.entries }.associate { it.toPair() }

    /** 모든 파일이 제 크기로 있으면 설치된 폴더, 아니면 `null`. */
    fun installedIn(root: File): File? =
        root.resolve(id).takeIf { dir -> installs.all { (name, bytes) -> dir.resolve(name).length() == bytes } }
}

private fun baseName(path: String) = path.substringAfterLast('/')

private const val SHERPA = "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models"
private const val SHERPA_SPEAKER =
    "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models"
private const val NEMOTRON_160 = "sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-160ms-int8-2026-06-11"
private const val NEMOTRON_320 = "sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-320ms-int8-2026-06-11"
private const val NEMOTRON = "sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-560ms-int8-2026-06-11"
private const val NEMOTRON_1120 = "sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-1120ms-int8-2026-06-11"
private const val COHERE_NANO =
    "https://huggingface.co/MerriWit/sherpa-onnx-cohere-transcribe-2.0-nano-int8-android/resolve/8c220d855c79aeeab664f04d56c0ad803c4d4521"
private const val SENSE_VOICE =
    "https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/2365baeacb507f821a0c8120fcee3d484dba7a07"
private const val QWEN3_ASR_06B =
    "https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25/resolve/68818b2313fe77bd06f6a7c5068ff3ef59d02b8a"
private const val WHISPER_SMALL =
    "https://huggingface.co/csukuangfj/sherpa-onnx-whisper-small/resolve/8f3c18b358db4d1f2fc1eae49d75cd20989e4309"
private const val WHISPER_TURBO =
    "https://huggingface.co/csukuangfj/sherpa-onnx-whisper-turbo/resolve/2ca6ff69fc878651b770880507669577ac41c2ff"
private const val PYANNOTE_SEG_30 =
    "https://huggingface.co/csukuangfj/sherpa-onnx-pyannote-segmentation-3-0/resolve/9403a6902bb58e3d5ae8c7e77c3422de279db2e0"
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
const val NEMOTRON_160MS_MODEL_ID = "nemotron-3.5-streaming-160ms"
const val NEMOTRON_320MS_MODEL_ID = "nemotron-3.5-streaming-320ms"
const val NEMOTRON_MODEL_ID = "nemotron-3.5-streaming-560ms"
const val NEMOTRON_1120MS_MODEL_ID = "nemotron-3.5-streaming-1120ms"
const val COHERE_NANO_MODEL_ID = "cohere-transcribe-2.0-nano-int8"
const val SENSE_VOICE_MODEL_ID = "sense-voice-small-int8"
const val QWEN3_ASR_06B_MODEL_ID = "qwen3-asr-0.6b-int8"
const val WHISPER_SMALL_MODEL_ID = "whisper-small-int8"
const val WHISPER_TURBO_MODEL_ID = "whisper-turbo-int8"

/** 공용 화자 구분(`pyannote-segmentation-3.0` + 임베딩 2종) 모델 ID. */
const val DIARIZATION_PYANNOTE_ID = "pyannote-segmentation-3.0"
const val DIARIZATION_CAMPPLUS_ID = "3dspeaker-campplus"
const val DIARIZATION_TITANET_ID = "nemo-titanet-large"

fun nemotronModelIdForLatency(latencyMs: Int): String = when (latencyMs) {
    160 -> NEMOTRON_160MS_MODEL_ID
    320 -> NEMOTRON_320MS_MODEL_ID
    1120 -> NEMOTRON_1120MS_MODEL_ID
    else -> NEMOTRON_MODEL_ID
}

fun diarizationEmbeddingModelId(raw: String): String =
    when (uniffi.weft.normalizeDiarizationEmbedding(raw)) {
        "titanet" -> DIARIZATION_TITANET_ID
        else -> DIARIZATION_CAMPPLUS_ID
    }

/** 기본 노출되는 주요 4개 TinyASR 언어팩(표시 순서). */
val TINYASR_PRIMARY_PACK_IDS: List<String> = listOf(
    TINYASR_KO_ID,
    TINYASR_EN_ID,
    TINYASR_JA_ID,
    TINYASR_ZH_ID,
)

/**
 * 전체 38개 TinyASR 언어팩 메타데이터.
 * `id`와 `langs`, 중복 언어 우선순위는 코어 `crates/core/src/backend/tinyasr.rs`와 일치한다.
 */
data class TinyAsrPackSpec(
    val id: String,
    val key: String,
    val displayName: String,
    val nativeLabel: String,
    val file: String,
    val langs: List<String>,
    val searchKeywords: String,
    val gzBytes: Long,
    val unpackedBytes: Long,
    val sha256: String,
)

val TINYASR_PACK_SPECS: List<TinyAsrPackSpec> = listOf(
    // 기존 4개 ID 하위 호환 유지
    TinyAsrPackSpec(
        id = TINYASR_KO_ID,
        key = "ko",
        displayName = "TinyASR Korean",
        nativeLabel = "한국어 (ko)",
        file = "ko.tzf",
        langs = listOf("ko"),
        searchKeywords = "korean 한국어 ko",
        gzBytes = 37_771_646,
        unpackedBytes = 42_241_406,
        sha256 = "90628502ceb88b0d06f7d47a0d01f2a2c5be7ff5df940050c8a58837396a24f0",
    ),
    TinyAsrPackSpec(
        id = TINYASR_EN_ID,
        key = "en",
        displayName = "TinyASR English (en-ru-uk)",
        nativeLabel = "English · Русский · Українська (en-ru-uk)",
        file = "en-ru-uk.tzf",
        langs = listOf("en", "ru", "uk"),
        searchKeywords = "english russian ukrainian 영어 러시아어 우크라이나어 en ru uk",
        gzBytes = 33_400_935,
        unpackedBytes = 38_257_705,
        sha256 = "5215d4e6c90b9c119f1267862d83833ba5b6ea9c28c5df4ebefe4265e26f2f53",
    ),
    TinyAsrPackSpec(
        id = TINYASR_JA_ID,
        key = "ja",
        displayName = "TinyASR Japanese",
        nativeLabel = "日本語 (ja)",
        file = "ja.tzf",
        langs = listOf("ja"),
        searchKeywords = "japanese 일본어 ja",
        gzBytes = 38_764_152,
        unpackedBytes = 43_302_166,
        sha256 = "a45ae9ceefd835f445129186d305162ee40a2c7603b2c8bd762e4a51cbb303d7",
    ),
    TinyAsrPackSpec(
        id = TINYASR_ZH_ID,
        key = "zh",
        displayName = "TinyASR Chinese",
        nativeLabel = "中文 (zh)",
        file = "zh.tzf",
        langs = listOf("zh"),
        searchKeywords = "chinese mandarin 중국어 zh",
        gzBytes = 37_248_428,
        unpackedBytes = 49_852_403,
        sha256 = "533cd1ccf30fc6f4e0308dfa81f80f0323bacc51a927c1850a24e7a8e176bb59",
    ),
    // 나머지 34개 팩 (TelegramMessenger/TinyASR 0b8ad96c)
    TinyAsrPackSpec(
        id = "tinyasr-am",
        key = "am",
        displayName = "TinyASR am",
        nativeLabel = "አማርኛ (am)",
        file = "am.tzf",
        langs = listOf("am"),
        searchKeywords = "amharic 암하라어 am",
        gzBytes = 36_730_123,
        unpackedBytes = 41_182_851,
        sha256 = "51a75b6df8bdc1b1d220015c5a9849499dfe63b8e1c59b7e9d4fa5777f6bb827",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-ar",
        key = "ar",
        displayName = "TinyASR ar",
        nativeLabel = "العربية (ar)",
        file = "ar.tzf",
        langs = listOf("ar"),
        searchKeywords = "arabic 아랍어 ar",
        gzBytes = 31_288_180,
        unpackedBytes = 47_732_701,
        sha256 = "ab77dcb6a17fd2b4b0d0ecf1534f6b1147ab28dbabcd6e5a4c4340bdd5eeb4e3",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-be",
        key = "be",
        displayName = "TinyASR be",
        nativeLabel = "Беларуская (be)",
        file = "be.tzf",
        langs = listOf("be"),
        searchKeywords = "belarusian 벨라루스어 be",
        gzBytes = 36_771_925,
        unpackedBytes = 41_182_431,
        sha256 = "550c75a2e67f7d9a8f9a294a30d174ea3d4e6823035ce7905581f034c406f744",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-bg-sr-hr-bs-sl-mk",
        key = "bg-sr-hr-bs-sl-mk",
        displayName = "TinyASR bg-sr-hr-bs-sl-mk",
        nativeLabel = "Български · Српски · Hrvatski · Bosanski · Slovenščina · Македонски (bg-sr-hr-bs-sl-mk)",
        file = "bg-sr-hr-bs-sl-mk.tzf",
        langs = listOf("bg", "sr", "hr", "bs", "sl", "mk"),
        searchKeywords = "bulgarian serbian croatian bosnian slovenian macedonian 불가리아어 세르비아어 크로아티아어 보스니아어 슬로베니아어 마케도니아어 bg sr hr bs sl mk",
        gzBytes = 36_792_910,
        unpackedBytes = 41_178_617,
        sha256 = "5a0818f88129b4ca15a6e5684901329a056661d9b8b8025d69ac8bb242d9d189",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-bn",
        key = "bn",
        displayName = "TinyASR bn",
        nativeLabel = "বাংলা (bn)",
        file = "bn.tzf",
        langs = listOf("bn"),
        searchKeywords = "bengali bangla 벵골어 bn",
        gzBytes = 35_834_382,
        unpackedBytes = 40_115_488,
        sha256 = "acf676cdf33b97072f83224a5af7af105f1a4d86d7e448b6a4afc5d387cba791",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-el",
        key = "el",
        displayName = "TinyASR el",
        nativeLabel = "Ελληνικά (el)",
        file = "el.tzf",
        langs = listOf("el"),
        searchKeywords = "greek 그리스어 el",
        gzBytes = 35_845_004,
        unpackedBytes = 40_113_843,
        sha256 = "d3f8672c1908d2bcc34c92ee33b32ea89deea0c0e94559b923d5b4a7f3cc2361",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-en-es-it-pt",
        key = "en-es-it-pt",
        displayName = "TinyASR en-es-it-pt",
        nativeLabel = "Español · Italiano · Português · English (en-es-it-pt)",
        file = "en-es-it-pt.tzf",
        langs = listOf("en", "es", "it", "pt"),
        searchKeywords = "english spanish italian portuguese 영어 스페인어 이탈리아어 포르투갈어 en es it pt",
        gzBytes = 32_201_841,
        unpackedBytes = 36_923_569,
        sha256 = "7f2dcfcf16abd076769291aff538afa48ae08697c1ec69b90c7b9896f28b2e20",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-en-fa",
        key = "en-fa",
        displayName = "TinyASR en-fa",
        nativeLabel = "English · فارسی (en-fa)",
        file = "en-fa.tzf",
        langs = listOf("en", "fa"),
        searchKeywords = "english persian farsi 영어 페르시아어 en fa",
        gzBytes = 30_111_631,
        unpackedBytes = 34_619_127,
        sha256 = "026ec5da9f9eede7619f2c18e1fe2766a389dd6368f998572d2edc7cb9e36411",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-en-km",
        key = "en-km",
        displayName = "TinyASR en-km",
        nativeLabel = "English · ខ្មែរ (en-km)",
        file = "en-km.tzf",
        langs = listOf("en", "km"),
        searchKeywords = "english khmer cambodian 영어 크메르어 en km",
        gzBytes = 30_127_841,
        unpackedBytes = 34_618_350,
        sha256 = "3c967ecf85208ef859f8610084df306b844f01a82f072aeda1413f960774d590",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-fa",
        key = "fa",
        displayName = "TinyASR fa",
        nativeLabel = "فارسی (fa)",
        file = "fa.tzf",
        langs = listOf("fa"),
        searchKeywords = "persian farsi 페르시아어 fa",
        gzBytes = 35_815_690,
        unpackedBytes = 40_114_515,
        sha256 = "88dce8f9af55e337f325834222808017fe5764a35e5a8ac52375b4779808e71f",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-fr-de",
        key = "fr-de",
        displayName = "TinyASR fr-de",
        nativeLabel = "Français · Deutsch (fr-de)",
        file = "fr-de.tzf",
        langs = listOf("fr", "de"),
        searchKeywords = "french german français deutsch 프랑스어 독일어 fr de",
        gzBytes = 32_274_593,
        unpackedBytes = 37_013_290,
        sha256 = "bad824503ae2250abab9004e36e863746e540209e01200a2294314e185a6b226",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-gu-bn-pa-si-or-as",
        key = "gu-bn-pa-si-or-as",
        displayName = "TinyASR gu-bn-pa-si-or-as",
        nativeLabel = "ગુજરાતી · বাংলা · ਪੰਜਾਬੀ · සිංහල · ଓଡ଼ିଆ · অসমীয়া (gu-bn-pa-si-or-as)",
        file = "gu-bn-pa-si-or-as.tzf",
        langs = listOf("gu", "bn", "pa", "si", "or", "as"),
        searchKeywords = "gujarati bengali punjabi sinhala odia assamese 구자라트어 벵골어 펀자브어 싱할라어 오디아어 아삼어 gu bn pa si or as",
        gzBytes = 38_290_793,
        unpackedBytes = 42_788_832,
        sha256 = "5199fb8981ed019731d7baa1b078043607814b9c10ee76f0ef741a4583d9c83d",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-he",
        key = "he",
        displayName = "TinyASR he",
        nativeLabel = "עברית (he)",
        file = "he.tzf",
        langs = listOf("he"),
        searchKeywords = "hebrew 히브리어 he",
        gzBytes = 37_799_563,
        unpackedBytes = 42_249_722,
        sha256 = "dcda824d137c690816796803af6dfccaab82beb3a1d9387e446803b12aa2d365",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-hi-mr-ur",
        key = "hi-mr-ur",
        displayName = "TinyASR hi-mr-ur",
        nativeLabel = "हिन्दी · मराठी · اردو (hi-mr-ur)",
        file = "hi-mr-ur.tzf",
        langs = listOf("hi", "mr", "ur"),
        searchKeywords = "hindi marathi urdu 힌디어 마라티어 우르두어 hi mr ur",
        gzBytes = 31_845_582,
        unpackedBytes = 42_916_681,
        sha256 = "e3e961db0dfb0fc7508b70015280a1e7aae97d5a458840ca08b7d475e59a94ed",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-hu-fi-et",
        key = "hu-fi-et",
        displayName = "TinyASR hu-fi-et",
        nativeLabel = "Magyar · Suomi · Eesti (hu-fi-et)",
        file = "hu-fi-et.tzf",
        langs = listOf("hu", "fi", "et"),
        searchKeywords = "hungarian finnish estonian 헝가리어 핀란드어 에스토니아어 hu fi et",
        gzBytes = 37_774_766,
        unpackedBytes = 42_240_304,
        sha256 = "1a9748a89206e1dd0d34111d36e9c26e6ce81118da9258287601adcaaebca353",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-id-ms",
        key = "id-ms",
        displayName = "TinyASR id-ms",
        nativeLabel = "Bahasa Indonesia · Bahasa Melayu (id-ms)",
        file = "id-ms.tzf",
        langs = listOf("id", "ms"),
        searchKeywords = "indonesian malay 인도네시아어 말레이어 id ms",
        gzBytes = 31_307_736,
        unpackedBytes = 37_020_915,
        sha256 = "5f4dc3a9a59b4ffbac3dfcef3cbd487c1859cb3967f38c1400e7a85230ae7eac",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-ka-hy",
        key = "ka-hy",
        displayName = "TinyASR ka-hy",
        nativeLabel = "ქართული · Հայերեն (ka-hy)",
        file = "ka-hy.tzf",
        langs = listOf("ka", "hy"),
        searchKeywords = "georgian armenian 조지아어 아르메니아어 ka hy",
        gzBytes = 36_813_389,
        unpackedBytes = 41_183_471,
        sha256 = "28977ea8f4dae34968e1bc8f717dc8c34773fdbad97e5991c4fa369e22e5d73b",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-kk-ky",
        key = "kk-ky",
        displayName = "TinyASR kk-ky",
        nativeLabel = "Қазақша · Кыргызча (kk-ky)",
        file = "kk-ky.tzf",
        langs = listOf("kk", "ky"),
        searchKeywords = "kazakh kyrgyz 카자흐어 키르기스어 kk ky",
        gzBytes = 37_766_858,
        unpackedBytes = 42_249_763,
        sha256 = "9af0bc3bb49824d7c5e02a9f81118b19d5d8984af75479a8ab18e8e0ccc7bd12",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-ku",
        key = "ku",
        displayName = "TinyASR ku",
        nativeLabel = "Kurdî (ku)",
        file = "ku.tzf",
        langs = listOf("ku"),
        searchKeywords = "kurdish sorani kurmanji 쿠르드어 ku ckb kmr",
        gzBytes = 36_787_158,
        unpackedBytes = 41_178_347,
        sha256 = "142e1985f19571e75761fecd7d40d27d67f6c21090e4245cdebbb28205b08ae8",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-lt-lv",
        key = "lt-lv",
        displayName = "TinyASR lt-lv",
        nativeLabel = "Lietuvių · Latviešu (lt-lv)",
        file = "lt-lv.tzf",
        langs = listOf("lt", "lv"),
        searchKeywords = "lithuanian latvian 리투아니아어 라트비아어 lt lv",
        gzBytes = 36_807_639,
        unpackedBytes = 41_175_992,
        sha256 = "908d833e27a77289c20ff114b9567e45836d33eb7b79af037df649906b7d6991",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-mn",
        key = "mn",
        displayName = "TinyASR mn",
        nativeLabel = "Монгол (mn)",
        file = "mn.tzf",
        langs = listOf("mn"),
        searchKeywords = "mongolian 몽골어 mn",
        gzBytes = 36_715_471,
        unpackedBytes = 41_184_009,
        sha256 = "4ad0c074a4996f2e7de27a96504b5967fb53dc218b1c701c7c7b34d87f50f295",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-my",
        key = "my",
        displayName = "TinyASR my",
        nativeLabel = "မြန်မာ (my)",
        file = "my.tzf",
        langs = listOf("my"),
        searchKeywords = "burmese myanmar 미얀마어 버마어 my",
        gzBytes = 35_838_550,
        unpackedBytes = 40_117_529,
        sha256 = "d0deec7b8c745e5f66424c3b98e745d300b0c5f881372a040216dfcbdffda7ce",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-nl-sv-no-da-is-af",
        key = "nl-sv-no-da-is-af",
        displayName = "TinyASR nl-sv-no-da-is-af",
        nativeLabel = "Nederlands · Svenska · Norsk (no/nb/nn) · Dansk · Íslenska · Afrikaans (nl-sv-no-da-is-af)",
        file = "nl-sv-no-da-is-af.tzf",
        langs = listOf("nl", "sv", "no", "da", "is", "af"),
        searchKeywords = "dutch swedish norwegian bokmal nynorsk danish icelandic afrikaans 네덜란드어 스웨덴어 노르웨이어 덴마크어 아이슬란드어 아프리칸스어 nl sv no nb nn da is af",
        gzBytes = 38_278_216,
        unpackedBytes = 42_774_575,
        sha256 = "f3953e13b986071c11fc333ae6d9ca973fc0a67e9364fb5203e4ac7082e8d234",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-pl-cs-sk",
        key = "pl-cs-sk",
        displayName = "TinyASR pl-cs-sk",
        nativeLabel = "Polski · Čeština · Slovenčina (pl-cs-sk)",
        file = "pl-cs-sk.tzf",
        langs = listOf("pl", "cs", "sk"),
        searchKeywords = "polish czech slovak 폴란드어 체코어 슬로바키아어 pl cs sk",
        gzBytes = 31_813_763,
        unpackedBytes = 39_697_123,
        sha256 = "66ecf9a7b787e9dc77e8b1eb56357e38f309101ea8c531825b34961f8da891fd",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-ro-sq",
        key = "ro-sq",
        displayName = "TinyASR ro-sq",
        nativeLabel = "Română · Shqip (ro-sq)",
        file = "ro-sq.tzf",
        langs = listOf("ro", "sq"),
        searchKeywords = "romanian albanian 루마니아어 알바니아어 ro sq",
        gzBytes = 36_809_390,
        unpackedBytes = 41_175_750,
        sha256 = "3ded1e7a2330cf38ebabbf1521d90f91ab6f3c32fbf01be009910fc190546d91",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-ta-te-kn-ml",
        key = "ta-te-kn-ml",
        displayName = "TinyASR ta-te-kn-ml",
        nativeLabel = "தமிழ் · తెలుగు · ಕನ್ನಡ · മലയാളം (ta-te-kn-ml)",
        file = "ta-te-kn-ml.tzf",
        langs = listOf("ta", "te", "kn", "ml"),
        searchKeywords = "tamil telugu kannada malayalam 타밀어 텔루구어 칸나다어 말라얄람어 ta te kn ml",
        gzBytes = 38_749_394,
        unpackedBytes = 43_324_246,
        sha256 = "650a602c38c3472f0edc7aed79419fa059dc1b8887dc2e49e2333503add04853",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-tg",
        key = "tg",
        displayName = "TinyASR tg",
        nativeLabel = "Тоҷикӣ (tg)",
        file = "tg.tzf",
        langs = listOf("tg"),
        searchKeywords = "tajik 타지크어 tg",
        gzBytes = 36_742_394,
        unpackedBytes = 41_182_427,
        sha256 = "362f72d70df36b7c7dfeb78b440165d2c3035468dcb39eed0997aa371ebe2f69",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-th-lo",
        key = "th-lo",
        displayName = "TinyASR th-lo",
        nativeLabel = "ไทย · ລາວ (th-lo)",
        file = "th-lo.tzf",
        langs = listOf("th", "lo"),
        searchKeywords = "thai lao 태국어 라오어 th lo",
        gzBytes = 36_804_870,
        unpackedBytes = 41_183_271,
        sha256 = "0293cfe94a3a344c308365e348570427d6436f7bcc737da961d69eedc4c2b7d8",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-tk",
        key = "tk",
        displayName = "TinyASR tk",
        nativeLabel = "Türkmençe (tk)",
        file = "tk.tzf",
        langs = listOf("tk"),
        searchKeywords = "turkmen 투르크멘어 tk",
        gzBytes = 36_778_359,
        unpackedBytes = 41_178_490,
        sha256 = "17c8a03f92f6a80f3d20536fea81b685b8fe801f7b2226c767cf0f27fb27c967",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-tr-az",
        key = "tr-az",
        displayName = "TinyASR tr-az",
        nativeLabel = "Türkçe · Azərbaycanca (tr-az)",
        file = "tr-az.tzf",
        langs = listOf("tr", "az"),
        searchKeywords = "turkish azerbaijani 튀르키예어 터키어 아제르바이잔어 tr az",
        gzBytes = 31_313_496,
        unpackedBytes = 37_020_527,
        sha256 = "8c24de3262e4615cb0734a32be7ebf9e48eaddf60d9a9bfd4f95d16bb0691a78",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-tt-ba",
        key = "tt-ba",
        displayName = "TinyASR tt-ba",
        nativeLabel = "Татарча · Башҡортса (tt-ba)",
        file = "tt-ba.tzf",
        langs = listOf("tt", "ba"),
        searchKeywords = "tatar bashkir 타타르어 바시키르어 tt ba",
        gzBytes = 37_754_681,
        unpackedBytes = 42_248_672,
        sha256 = "3417ec872ce7cd9fff0935534a01d788d05b66d5c3e1b6c84f2b46d020442052",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-uz",
        key = "uz",
        displayName = "TinyASR uz",
        nativeLabel = "Oʻzbekcha (uz)",
        file = "uz.tzf",
        langs = listOf("uz"),
        searchKeywords = "uzbek 우즈베크어 uz",
        gzBytes = 34_192_838,
        unpackedBytes = 39_151_265,
        sha256 = "28593eb4d94907077162a508c3953913e25ee1ae7e1c49888812e86e4a955546",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-vi",
        key = "vi",
        displayName = "TinyASR vi",
        nativeLabel = "Tiếng Việt (vi)",
        file = "vi.tzf",
        langs = listOf("vi"),
        searchKeywords = "vietnamese 베트남어 vi",
        gzBytes = 36_794_068,
        unpackedBytes = 41_179_177,
        sha256 = "57435cb0ccc03aabd571b15fe550dcb5474f7abc75d4e7f541aaa7d5cf6d25fe",
    ),
    TinyAsrPackSpec(
        id = "tinyasr-yue",
        key = "yue",
        displayName = "TinyASR yue",
        nativeLabel = "粵語 (yue)",
        file = "yue.tzf",
        langs = listOf("yue"),
        searchKeywords = "cantonese yue 광둥어 yue",
        gzBytes = 39_728_127,
        unpackedBytes = 44_359_429,
        sha256 = "8e7cce5aed5c546930259bb7f0eb5073b72194c2a403775b5b30e00c32fec29e",
    ),
)

/** 전체 지원 TinyASR 언어팩(주요 4팩 우선). */
val TINYASR_LANGUAGE_PACK_IDS: Map<String, String> =
    TINYASR_PACK_SPECS.associateTo(linkedMapOf()) { it.key to it.id }

/** 각 팩 ID가 지원하는 기본 ISO 언어 코드 목록. */
val TINYASR_PACK_LANGS: Map<String, List<String>> =
    TINYASR_PACK_SPECS.associate { it.id to it.langs }

private val TINYASR_PACK_META_BY_ID: Map<String, TinyAsrPackSpec> =
    TINYASR_PACK_SPECS.associateBy { it.id }

/** 중복 언어(`en`, `bn`, `fa`)의 코어와 동일한 우선순위. */
private val TINYASR_LANG_PRIORITY: Map<String, List<String>> = mapOf(
    "en" to listOf(TINYASR_EN_ID, "tinyasr-en-es-it-pt", "tinyasr-en-fa", "tinyasr-en-km"),
    "bn" to listOf("tinyasr-bn", "tinyasr-gu-bn-pa-si-or-as"),
    "fa" to listOf("tinyasr-fa", "tinyasr-en-fa"),
)

val TINYASR_AUX_IDS: Set<String> = setOf(TINYASR_LID_ID, TINYASR_VAD_ID)

fun isTinyAsrModelId(id: String): Boolean =
    id.trim().let { it == TINYASR_MODEL_ID || it.startsWith("tinyasr-") }

fun normalizeSpeechLanguage(raw: String): String {
    val base = raw.trim().lowercase().substringBefore('-').substringBefore('_')
    return when (base) {
        "nb", "nn" -> "no"
        else -> base
    }
}

/** 팩의 사람이 읽기 좋은 자국어+코드 표기. */
fun tinyAsrPackLabel(id: String): String? = TINYASR_PACK_META_BY_ID[id]?.nativeLabel

/** 검색어(언어명·자국어·ISO 코드·팩 ID)로 TinyASR 언어팩을 필터링한다. */
fun tinyAsrPackMatchesQuery(id: String, query: String): Boolean {
    val q = query.trim().lowercase()
    if (q.isEmpty()) return true
    val spec = TINYASR_PACK_META_BY_ID[id] ?: return false
    val tokens = q.split(Regex("\\s+")).filter { it.isNotEmpty() }
    val haystack = buildString {
        append(spec.id.lowercase()).append(' ')
        append(spec.displayName.lowercase()).append(' ')
        append(spec.nativeLabel.lowercase()).append(' ')
        append(spec.searchKeywords.lowercase())
    }
    return tokens.all { it in haystack }
}

/** `speech_language`를 지원하는 모든 TinyASR 언어팩 ID(우선순위 순). */
fun tinyAsrPackIdsForLanguage(language: String): List<String> {
    val lang = normalizeSpeechLanguage(language)
    if (lang.isEmpty()) return emptyList()
    TINYASR_LANG_PRIORITY[lang]?.let { return it }
    return TINYASR_PACK_SPECS.filter { lang in it.langs }.map { it.id }
}

/** `speech_language`에 맞는 최우선 TinyASR 언어팩 ID. 미지원 언어이면 `null`. */
fun tinyAsrPackIdForLanguage(language: String): String? =
    tinyAsrPackIdsForLanguage(language).firstOrNull()

/** 코어 `tinyasr.rs`의 `resolve_selection`과 같은 준비 상태 판정. */
enum class TinyAsrStatus {
    READY,
    MISSING_PACK,
    MISSING_VAD,
    MISSING_LID,
    UNSUPPORTED_LANGUAGE,
}

fun tinyAsrStatus(speechLanguage: String, states: Map<String, ModelState>): TinyAsrStatus {
    val readyPacks = TINYASR_PACK_SPECS.filter { states[it.id] == ModelState.Ready }
    val hasVad = states[TINYASR_VAD_ID] == ModelState.Ready
    val hasLid = states[TINYASR_LID_ID] == ModelState.Ready
    val lang = normalizeSpeechLanguage(speechLanguage)
    if (lang.isNotEmpty()) {
        val candidates = tinyAsrPackIdsForLanguage(lang)
        if (candidates.isEmpty()) return TinyAsrStatus.UNSUPPORTED_LANGUAGE
        if (candidates.none { states[it] == ModelState.Ready }) return TinyAsrStatus.MISSING_PACK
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
    if (packId !in TINYASR_PACK_META_BY_ID) return emptyList()
    fun pendingOrReady(id: String) = when (states[id]) {
        ModelState.Ready, ModelState.Installing, is ModelState.Downloading -> true
        else -> false
    }
    return buildList {
        if (!pendingOrReady(TINYASR_VAD_ID)) add(TINYASR_VAD_ID)
        val activePackCount = TINYASR_PACK_SPECS.count { it.id == packId || pendingOrReady(it.id) }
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
val TINYASR_CATALOG: List<CatalogModel> = TINYASR_PACK_SPECS.map { spec ->
    tinyAsrPack(
        id = spec.id,
        name = spec.displayName,
        file = spec.file,
        gzBytes = spec.gzBytes,
        unpackedBytes = spec.unpackedBytes,
        sha256 = spec.sha256,
        memoryBytes = 120_000_000,
    )
} + listOf(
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
        id = COHERE_NANO_MODEL_ID,
        kind = ModelKind.STT,
        name = "Cohere Transcribe 2.0 Nano (int8)",
        recommended = false,
        files = listOf(
            RemoteFile(
                "$COHERE_NANO/encoder.onnx",
                2_434_985,
                "c4ef6ee9a3f15c99b3ee709de848e1336fc1cc4d64480ab2edae7abecf9bf76c",
            ),
            RemoteFile(
                "$COHERE_NANO/encoder.onnx.data",
                371_791_872,
                "3598ea22525ec29c7a4f59b13833fd98c68efb9df9cb84702de1c848307ddece",
            ),
            RemoteFile(
                "$COHERE_NANO/decoder.onnx",
                451_734,
                "8a06b5a608fefb47ad60c8d7e9371dbae1b4d4fa76b747b5b900e24aac676db6",
            ),
            RemoteFile(
                "$COHERE_NANO/decoder.onnx.data",
                180_408_320,
                "c5dbd23efecabbb828ccdedecb9da6d466f8057f4533dbde5c9635010f7deab4",
            ),
            RemoteFile(
                "$COHERE_NANO/tokens.txt",
                207_432,
                "21ab6cd6f8e45f78021764f2e904e66434ff3a82508463a7f0a218eada320899",
            ),
            VAD,
        ),
        // 폰에서는 재지 않았다. 가중치 합(약 556 MB)에 ONNX 런타임 여유를 더한 추정치다.
        memoryBytes = 850_000_000,
        sttEngine = SttEngine.OFFLINE_COHERE,
        requiresExplicitLanguage = true,
    ),
    CatalogModel(
        id = SENSE_VOICE_MODEL_ID,
        kind = ModelKind.STT,
        name = "SenseVoice Small (int8)",
        recommended = false,
        files = listOf(
            RemoteFile(
                "$SENSE_VOICE/model.int8.onnx",
                239_233_841,
                "c71f0ce00bec95b07744e116345e33d8cbbe08cef896382cf907bf4b51a2cd51",
            ),
            RemoteFile(
                "$SENSE_VOICE/tokens.txt",
                315_894,
                "f449eb28dc567533d7fa59be34e2abca8784f771850c78a47fb731a31429a1dc",
            ),
            VAD,
        ),
        // 폰에서는 재지 않았다. 가중치 합(약 240 MB)에 ONNX 런타임 여유를 더한 추정치다.
        memoryBytes = 450_000_000,
        sttEngine = SttEngine.OFFLINE_SENSE_VOICE,
        requiresExplicitLanguage = false,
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
    CatalogModel(
        id = QWEN3_ASR_06B_MODEL_ID,
        kind = ModelKind.STT,
        name = "Qwen3-ASR 0.6B (int8)",
        recommended = false,
        files = listOf(
            RemoteFile(
                "$QWEN3_ASR_06B/conv_frontend.onnx",
                44_148_281,
                "d22dc4423e0940e49884e903d2ea2f7e5567c14fc1aed97e4e26d6b8f208ef9e",
            ),
            RemoteFile(
                "$QWEN3_ASR_06B/encoder.int8.onnx",
                182_491_662,
                "60748d3e6744a57c9c91e1b17424a6c2990567e8adceb0783940c03ed98fa9d9",
            ),
            RemoteFile(
                "$QWEN3_ASR_06B/decoder.int8.onnx",
                755_914_231,
                "4f6885be5959ae26af3089d38ee7972c5fafbeeb1cf8d5e76eab6d8b61ca5771",
            ),
            RemoteFile(
                "$QWEN3_ASR_06B/tokenizer/vocab.json",
                2_776_833,
                "ca10d7e9fb3ed18575dd1e277a2579c16d108e32f27439684afa0e10b1440910",
                installPath = "tokenizer/vocab.json",
            ),
            RemoteFile(
                "$QWEN3_ASR_06B/tokenizer/merges.txt",
                1_671_853,
                "8831e4f1a044471340f7c0a83d7bd71306a5b867e95fd870f74d0c5308a904d5",
                installPath = "tokenizer/merges.txt",
            ),
            RemoteFile(
                "$QWEN3_ASR_06B/tokenizer/tokenizer_config.json",
                12_487,
                "4942d005604266809309cabc9f4e9cb89ce855d59b14681fdc0e1cc62ea26c4c",
                installPath = "tokenizer/tokenizer_config.json",
            ),
            VAD,
        ),
        // docs/13-model-selection.md §13.2: 고RAM 주의 (~1.9 GB).
        memoryBytes = 1_900_000_000,
        sttEngine = SttEngine.OFFLINE_QWEN3_ASR,
        requiresExplicitLanguage = false,
        highMemoryWarning = true,
    ),
    CatalogModel(
        id = WHISPER_SMALL_MODEL_ID,
        kind = ModelKind.STT,
        name = "Whisper small (int8)",
        recommended = false,
        files = listOf(
            RemoteFile(
                "$WHISPER_SMALL/small-encoder.int8.onnx",
                112_442_483,
                "4cbe7b22fa9026b843b60a68640c747de05bafb1a11b57edc0e66c232d9f33a9",
            ),
            RemoteFile(
                "$WHISPER_SMALL/small-decoder.int8.onnx",
                262_226_114,
                "acad50b5c782696e91b55914cc5ab4f756f1532f76e22aa6fc615f39fb69a8ee",
            ),
            RemoteFile(
                "$WHISPER_SMALL/small-tokens.txt",
                816_730,
                "b34b360dbb493e781e479794586d661700670d65564001f23024971d1f2fa126",
            ),
            VAD,
        ),
        memoryBytes = 650_000_000,
        sttEngine = SttEngine.OFFLINE_WHISPER,
        requiresExplicitLanguage = false,
    ),
    CatalogModel(
        id = WHISPER_TURBO_MODEL_ID,
        kind = ModelKind.STT,
        name = "Whisper large-v3-turbo (int8)",
        recommended = false,
        files = listOf(
            RemoteFile(
                "$WHISPER_TURBO/turbo-encoder.int8.onnx",
                674_716_297,
                "b02dcdf54f348741e93fe732b67d933c8dcb6735655f710640143081db38878b",
            ),
            RemoteFile(
                "$WHISPER_TURBO/turbo-decoder.int8.onnx",
                361_080_764,
                "20accd02388482eb3a46bd615631adfdc85e1eb2c7db9ea3f02a40ffe6b81547",
            ),
            RemoteFile(
                "$WHISPER_TURBO/turbo-tokens.txt",
                816_730,
                "b34b360dbb493e781e479794586d661700670d65564001f23024971d1f2fa126",
            ),
            VAD,
        ),
        // docs/13-model-selection.md §13.2: 고RAM 주의 (~1.7 GB).
        memoryBytes = 1_700_000_000,
        sttEngine = SttEngine.OFFLINE_WHISPER,
        requiresExplicitLanguage = false,
        highMemoryWarning = true,
    ),
    CatalogModel(
        id = NEMOTRON_160MS_MODEL_ID,
        kind = ModelKind.STT,
        name = "Nemotron 3.5 ASR Streaming 0.6B (160ms)",
        recommended = false,
        files = listOf(
            RemoteFile(
                "$SHERPA/$NEMOTRON_160.tar.bz2",
                475_273_363,
                "a81909a1780d84cff16d73c15e13e67d9d81d8839faf14870d507d8499f7a61a",
                mapOf(
                    "$NEMOTRON_160/encoder.int8.onnx" to 657_601_518,
                    "$NEMOTRON_160/decoder.int8.onnx" to 14_978_075,
                    "$NEMOTRON_160/joiner.int8.onnx" to 9_504_438,
                    "$NEMOTRON_160/tokens.txt" to 131_440,
                ),
            ),
            VAD,
        ),
        memoryBytes = 900_000_000,
        sttEngine = SttEngine.ONLINE_NEMOTRON,
    ),
    CatalogModel(
        id = NEMOTRON_320MS_MODEL_ID,
        kind = ModelKind.STT,
        name = "Nemotron 3.5 ASR Streaming 0.6B (320ms)",
        recommended = false,
        files = listOf(
            RemoteFile(
                "$SHERPA/$NEMOTRON_320.tar.bz2",
                475_272_949,
                "5f311142337a5c161e92d49f7a3009d8607d3836f39d610bff5307c74d1d2c53",
                mapOf(
                    "$NEMOTRON_320/encoder.int8.onnx" to 657_601_518,
                    "$NEMOTRON_320/decoder.int8.onnx" to 14_978_075,
                    "$NEMOTRON_320/joiner.int8.onnx" to 9_504_438,
                    "$NEMOTRON_320/tokens.txt" to 131_440,
                ),
            ),
            VAD,
        ),
        memoryBytes = 900_000_000,
        sttEngine = SttEngine.ONLINE_NEMOTRON,
    ),
    CatalogModel(
        id = NEMOTRON_1120MS_MODEL_ID,
        kind = ModelKind.STT,
        name = "Nemotron 3.5 ASR Streaming 0.6B (1120ms)",
        recommended = false,
        files = listOf(
            RemoteFile(
                "$SHERPA/$NEMOTRON_1120.tar.bz2",
                475_276_334,
                "adbdd5e9fef87300c37cebfcfc4f1ebe56845c860c8a760af0a1dd65ce9beed3",
                mapOf(
                    "$NEMOTRON_1120/encoder.int8.onnx" to 657_601_521,
                    "$NEMOTRON_1120/decoder.int8.onnx" to 14_978_075,
                    "$NEMOTRON_1120/joiner.int8.onnx" to 9_504_438,
                    "$NEMOTRON_1120/tokens.txt" to 131_440,
                ),
            ),
            VAD,
        ),
        memoryBytes = 900_000_000,
        sttEngine = SttEngine.ONLINE_NEMOTRON,
    ),
) + LLAMA_CATALOG

/**
 * 공용 화자 구분(`pyannote-segmentation-3.0` + 임베딩 2종) 모델 카탈로그(docs/13-model-selection.md §13.4).
 * `LocalInference` STT/LLM 탐색과 섞이지 않도록 `CATALOG`와 분리해 둔다.
 */
val DIARIZATION_CATALOG: List<CatalogModel> = listOf(
    CatalogModel(
        id = DIARIZATION_PYANNOTE_ID,
        kind = ModelKind.DIARIZATION,
        name = "pyannote-segmentation-3.0",
        recommended = true,
        files = listOf(
            RemoteFile(
                "$PYANNOTE_SEG_30/model.int8.onnx",
                1_540_506,
                "d582f4b4c6b48205de7e0643c57df0df5615a3c176189be3fc461e9d18827b5d",
            ),
        ),
        memoryBytes = 120_000_000,
    ),
    CatalogModel(
        id = DIARIZATION_CAMPPLUS_ID,
        kind = ModelKind.DIARIZATION,
        name = "3D-Speaker CAM++",
        recommended = true,
        files = listOf(
            RemoteFile(
                "$SHERPA_SPEAKER/3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx",
                28_281_165,
                "53cab20ba8f2eb2f6e2d89ecc18e88ef3222169b61b4419cbc13666744a4574b",
            ),
        ),
        memoryBytes = 180_000_000,
    ),
    CatalogModel(
        id = DIARIZATION_TITANET_ID,
        kind = ModelKind.DIARIZATION,
        name = "NVIDIA NeMo TitaNet Large",
        recommended = false,
        files = listOf(
            RemoteFile(
                "$SHERPA_SPEAKER/nemo_en_titanet_large.onnx",
                101_405_493,
                "d51abcf31717ef28162f26acb9d44dd4127c3d44c9b8624f699f3425daca8e77",
            ),
        ),
        memoryBytes = 350_000_000,
    ),
)

/**
 * `ModelDownloads`가 내려받기·삭제·상태 조회·고아 정리 시 관리하는 전체 목록.
 * `LocalInference`는 계속 `CATALOG`만 읽어 `.tzf`/화자 구분 폴더를 STT·LLM으로 잘못 열지 않는다.
 */
val DOWNLOAD_CATALOG: List<CatalogModel> = CATALOG + TINYASR_CATALOG + DIARIZATION_CATALOG
