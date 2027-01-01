package org.libreomi.app.ui

import java.net.URLDecoder
import java.time.DayOfWeek
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.YearMonth
import java.time.ZoneId
import java.time.ZoneOffset
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.libreomi.app.R
import org.libreomi.app.platform.LOCAL_CALENDAR_ACCOUNT_TYPE
import org.libreomi.app.platform.LocalCalendarEvent
import org.libreomi.app.platform.LocalCalendarInfo
import org.libreomi.app.platform.calendarGroupSelectionCount
import org.libreomi.app.platform.groupCalendarsByAccount
import org.libreomi.app.platform.isLocalAccount
import org.libreomi.app.platform.toggleCalendarAccount
import org.libreomi.app.session.BUTTON_TOGGLE_SOURCE_OMI
import org.libreomi.app.session.BUTTON_TOGGLE_SOURCE_PHONE_MIC
import org.libreomi.app.session.SessionProblem
import org.libreomi.app.session.ToggleOutcome
import org.libreomi.app.session.buttonToggleSourceValue
import org.libreomi.app.session.parseButtonToggleSource
import org.libreomi.app.session.resolveToggleOutcome
import org.libreomi.app.inference.CATALOG
import org.libreomi.app.inference.COHERE_NANO_MODEL_ID
import org.libreomi.app.inference.DIARIZATION_CAMPPLUS_ID
import org.libreomi.app.inference.DIARIZATION_CATALOG
import org.libreomi.app.inference.DIARIZATION_PYANNOTE_ID
import org.libreomi.app.inference.DIARIZATION_TITANET_ID
import org.libreomi.app.inference.DOWNLOAD_CATALOG
import org.libreomi.app.inference.GEMMA_4_E2B_GGUF_MODEL_ID
import org.libreomi.app.inference.HY_MT3_1_8B_GGUF_MODEL_ID
import org.libreomi.app.inference.LLAMA_CATALOG
import org.libreomi.app.inference.NEMOTRON_1120MS_MODEL_ID
import org.libreomi.app.inference.NEMOTRON_160MS_MODEL_ID
import org.libreomi.app.inference.NEMOTRON_320MS_MODEL_ID
import org.libreomi.app.inference.QWEN3_ASR_06B_MODEL_ID
import org.libreomi.app.inference.QWEN_3_5_2B_GGUF_MODEL_ID
import org.libreomi.app.inference.QWEN_3_5_4B_GGUF_MODEL_ID
import org.libreomi.app.inference.WHISPER_SMALL_MODEL_ID
import org.libreomi.app.inference.WHISPER_TURBO_MODEL_ID
import org.libreomi.app.inference.ModelInfo
import org.libreomi.app.inference.ModelKind
import org.libreomi.app.inference.ModelManager
import org.libreomi.app.inference.ModelState
import org.libreomi.app.inference.NEMOTRON_MODEL_ID
import org.libreomi.app.inference.SENSE_VOICE_MODEL_ID
import org.libreomi.app.inference.TINYASR_CATALOG
import org.libreomi.app.inference.TINYASR_EN_ID
import org.libreomi.app.inference.TINYASR_JA_ID
import org.libreomi.app.inference.TINYASR_KO_ID
import org.libreomi.app.inference.TINYASR_LANGUAGE_PACK_IDS
import org.libreomi.app.inference.TINYASR_LID_ID
import org.libreomi.app.inference.TINYASR_MODEL_ID
import org.libreomi.app.inference.TINYASR_PACK_LANGS
import org.libreomi.app.inference.TINYASR_PACK_SPECS
import org.libreomi.app.inference.TINYASR_PRIMARY_PACK_IDS
import org.libreomi.app.inference.TINYASR_VAD_ID
import org.libreomi.app.inference.TINYASR_ZH_ID
import org.libreomi.app.inference.TinyAsrStatus
import org.libreomi.app.inference.isTinyAsrModelId
import org.libreomi.app.inference.requiredTinyAsrExtras
import org.libreomi.app.inference.tinyAsrPackIdForLanguage
import org.libreomi.app.inference.tinyAsrPackIdsForLanguage
import org.libreomi.app.inference.tinyAsrPackLabel
import org.libreomi.app.inference.tinyAsrPackMatchesQuery
import org.libreomi.app.inference.tinyAsrStatus
import uniffi.weft.ActiveJob
import uniffi.weft.AudioRetention
import uniffi.weft.Backend
import uniffi.weft.ButtonAction
import uniffi.weft.CloudLlm
import uniffi.weft.CloudStt
import uniffi.weft.Conversation
import uniffi.weft.ConversationSummary
import uniffi.weft.CopyPreset
import uniffi.weft.CoreException
import uniffi.weft.CustomHeader
import uniffi.weft.DayBucket
import uniffi.weft.EgressPolicy
import uniffi.weft.Failure
import uniffi.weft.FailureKind
import uniffi.weft.Job
import uniffi.weft.Marker
import uniffi.weft.MarkerKind
import uniffi.weft.Memory
import uniffi.weft.QueueProgress
import uniffi.weft.ReplacementRule
import uniffi.weft.SecretKey
import uniffi.weft.Segment
import uniffi.weft.CohereOptions
import uniffi.weft.LocalLlmOptions
import uniffi.weft.NemotronOptions
import uniffi.weft.OnDeviceModelOptions
import uniffi.weft.QwenAsrOptions
import uniffi.weft.SenseVoiceOptions
import uniffi.weft.ServerProfile
import uniffi.weft.Settings
import uniffi.weft.StageProgress
import uniffi.weft.Task
import uniffi.weft.TinyAsrOptions
import uniffi.weft.WhisperOptions
import uniffi.weft.opencodeGoPreset

class ScreenLogicTest {
    private val settings = Settings(
        stt = Backend.ON_DEVICE, llm = Backend.ON_DEVICE,
        egressPolicy = EgressPolicy.STANDARD,
        allowModelDownloadInDeviceOnly = false,
        allowLoopbackMcpInDeviceOnly = false,
        visibleCalendarIds = emptyList(),
        useCalendarContextForSummary = false,
        sessionIdleReminderMs = 0L,
        audioRetention = AudioRetention.DELETE_AFTER_TRANSCRIBE,
        sttFallbacks = emptyList(), llmFallbacks = emptyList(),
        speechLanguage = "", terms = emptyList(), replacements = emptyList(),
        cloudStt = CloudStt.GEMINI, cloudLlm = CloudLlm.GEMINI, cloudSttModel = "", cloudLlmModel = "",
        cloudSttModels = emptyMap(), cloudLlmModels = emptyMap(),
        customLlmUrl = "", customLlmModel = "", customLlmHeaders = emptyList(), widgetInputSource = "",
        buttonToggleSource = "omi", acpAgentId = "", acpCustomCommand = "", acpCustomArgs = emptyList(),
        serverUrl = "", servers = emptyList(),
        onDeviceSttModel = "", tinyasrThreads = 0.toUByte(), onDeviceLlmModel = "",
        modelOptions = OnDeviceModelOptions(
            tinyasr = TinyAsrOptions(language = "", threads = 0.toUByte()),
            cohere = CohereOptions(language = "", usePunct = true, useItn = true, threads = 0.toUByte()),
            senseVoice = SenseVoiceOptions(language = "", useItn = true, threads = 0.toUByte()),
            whisper = WhisperOptions(language = "", threads = 0.toUByte()),
            qwenAsr = QwenAsrOptions(language = "", chunkSeconds = 25.toUByte(), threads = 0.toUByte(), hotwords = ""),
            nemotron = NemotronOptions(latencyMs = 560.toUShort(), threads = 0.toUByte()),
            llm = LocalLlmOptions(threads = 0.toUByte(), disableThinking = true, useGpu = true, contextSize = 8192u),
        ),
        diarizationEnabled = true, diarizationEmbeddingModel = "campplus",
        diarizationThreshold = 0.5f, diarizationMaxSpeakers = 0.toUByte(), diarizationThreads = 0.toUByte(),
        vaultFolder = "", notePathRule = "", dailyPathRule = "", dailyNotes = true, savedDeviceId = "", savedDeviceName = "", recordingPaused = false,
        buttonSingleTap = ButtonAction.ASK, buttonDoubleTap = ButtonAction.SAVE_CONVERSATION, mcpEnabled = false, appLanguage = "",
        notifyBattery = true, notifyTaskReminders = true, notifyProcessing = true, exactTaskReminders = false,
        captureBleSession = false, rationaleShown = false, batteryPromptShown = false, llmPrices = emptyMap(),
    )

    private fun missing(change: Settings.() -> Settings, vararg secrets: SecretKey, ready: Boolean = false) =
        gaps(settings.change(), secrets.toSet()) { ready }

    @Test
    fun gapsNameWhatTheChosenProcessingLacks() {
        assertEquals(listOf(Gap.STT_MODEL, Gap.LLM_MODEL), missing({ this }))
        assertEquals(emptyList<Gap>(), missing({ this }, ready = true))

        val cloud: Settings.() -> Settings = { copy(stt = Backend.CLOUD, llm = Backend.CLOUD) }
        assertEquals(listOf(Gap.STT_KEY, Gap.LLM_KEY), missing(cloud))
        assertEquals(emptyList<Gap>(), missing(cloud, SecretKey.GEMINI))
        assertEquals(listOf(Gap.STT_KEY), missing({ cloud().copy(cloudStt = CloudStt.DEEPGRAM) }, SecretKey.GEMINI))
        val split: Settings.() -> Settings = { copy(llm = Backend.CLOUD, cloudLlm = CloudLlm.OPEN_AI) }
        assertEquals(listOf(Gap.LLM_KEY), missing(split, SecretKey.GEMINI, ready = true))
        assertEquals(emptyList<Gap>(), missing(split, SecretKey.OPEN_AI, ready = true))

        val server: Settings.() -> Settings = { copy(stt = Backend.SERVER, llm = Backend.SERVER) }
        // 다중 서버에서는 프로파일이 0개이면 토큰을 넣을 대상(server_token:<id>)도 없으므로 주소 누락만 먼저 알린다.
        assertEquals(listOf(Gap.SERVER_ADDRESS), missing(server))
        assertEquals(
            listOf(Gap.SERVER_TOKEN),
            missing({ server().copy(serverUrl = "https://mac.example") }),
        )
        assertEquals(
            emptyList<Gap>(),
            missing({ server().copy(serverUrl = "https://mac.example") }, SecretKey.SERVER_TOKEN),
        )
        assertEquals(listOf(Gap.LLM_SERVER), missing({ copy(llm = Backend.SERVER) }, ready = true))
    }

    @Test
    fun aCustomLlmNeedsAnAddressAndModelButNoKey() {
        val custom: Settings.() -> Settings = { copy(llm = Backend.CLOUD, cloudLlm = CloudLlm.CUSTOM) }
        assertEquals(listOf(Gap.LLM_ADDRESS), missing({ custom().copy(customLlmUrl = "https://a.example") }, ready = true))
        assertEquals(
            emptyList<Gap>(),
            missing({ custom().copy(customLlmUrl = "https://a.example", customLlmModel = "m") }, ready = true),
        )
    }

    @Test
    fun anUnsetOrUnknownModelFallsBackToTheRecommendedOne() {
        val models = listOf(
            ModelInfo("a", ModelKind.STT, "A", 1, false),
            ModelInfo("b", ModelKind.STT, "B", 1, true),
            ModelInfo("c", ModelKind.LLM, "C", 1, true),
        )
        assertEquals("a", models.chosen(ModelKind.STT, "a")?.id)
        assertEquals("b", models.chosen(ModelKind.STT, "")?.id)
        assertEquals("b", models.chosen(ModelKind.STT, "c")?.id)
    }

    @Test
    fun theModelInUseCanAlwaysBePicked() {
        assertEquals(listOf("mine", "a"), modelChoices("mine", listOf("a", "mine", "a")))
        assertEquals(listOf("a"), modelChoices("", listOf("a")))
    }

    @Test
    fun addressesAreChecked() {
        for ((input, expected) in mapOf(
            " " to UrlCheck.EMPTY,
            "https://mac.example:7443/v1 " to UrlCheck.OK,
            "HTTP://10.0.0.2:80" to UrlCheck.INSECURE,
            "mac.example" to UrlCheck.INVALID,
            "ftp://mac.example" to UrlCheck.INVALID,
            "https://" to UrlCheck.INVALID,
            "https://user:pass@mac.example" to UrlCheck.INVALID,
            "https://a b" to UrlCheck.INVALID,
        )) {
            assertEquals(input, expected, checkUrl(input))
        }
    }

    @Test
    fun pricesAreNumbersNotBelowZero() {
        assertEquals(0.25, parsePrice(" 0,25 ")!!, 0.0)
        assertEquals(3.0, parsePrice("3")!!, 0.0)
        for (bad in listOf("", "-1", "abc", "NaN", "Infinity")) assertNull(bad, parsePrice(bad))
    }

    @Test
    fun everyKnownReasonForMissingConfigurationHasItsOwnText() {
        val reasons = listOf("key", "address", "token", "model", "stt model", "llm model", "vault folder")
        val texts = reasons.map { Failure(FailureKind.NOT_CONFIGURED, it).problem() }
        assertEquals(reasons.size, texts.map { it.text }.toSet().size)
        assertEquals(listOf(null), texts.map { it.detail }.distinct())
        assertEquals(
            Problem(R.string.failure_not_configured, "something new"),
            Failure(FailureKind.NOT_CONFIGURED, "something new").problem(),
        )
    }

    @Test
    fun exceptionsKeepTheReasonOfTheService() {
        assertEquals(
            Problem(R.string.failure_permanent, "bad key"),
            CoreException.Backend(FailureKind.PERMANENT, "bad key").problem(),
        )
        // 보안 저장소의 이유는 사용자에게 쓸모가 없다.
        assertNull(CoreException.Secret("keystore").problem().detail)
    }

    private fun job(id: String, error: String?, held: Boolean = false, next: Long = 0) =
        Job(id, "note", "c", "", 1u, next, held, error, 0)

    @Test
    fun jobsExplainWhyTheyWait() {
        assertNull(job("a", null).problem())
        assertEquals(R.string.failure_no_folder, job("a", "not configured: vault folder", true).problem()?.text)
        assertEquals(R.string.queue_note_edited, job("a", "note was edited outside the app", true).problem()?.text)
        for ((error, text) in listOf(
            "daily note has no usable markers" to R.string.queue_daily_markers,
            "daily note was updated but not moved to the new path" to R.string.queue_daily_not_moved,
            "not configured: note path rule" to R.string.failure_path_rule,
        )) {
            assertEquals(text, job("a", error, true).problem()?.text)
        }
        assertEquals(Problem(R.string.queue_held_reason, "x"), job("a", "x", true).problem())
        assertEquals(Problem(R.string.queue_retry_reason, "x"), job("a", "x").problem())
    }

    @Test
    fun stoppedJobsComeFirst() {
        val jobs = listOf(job("late", null, next = 9), job("soon", null, next = 1), job("held", "x", true, 99))
        assertEquals(listOf("held", "soon", "late"), queueOrder(jobs).map { it.id })
    }

    @Test
    fun activeJobsComeAfterHeldAndBeforeWaiting() {
        val jobs = listOf(
            job("waiting", null, next = 1),
            job("active_last_try", null, held = true, next = 99),
            job("held", "x", held = true, next = 50),
        )
        assertEquals(
            listOf("held", "active_last_try", "waiting"),
            queueOrder(jobs, setOf("active_last_try")).map { it.id },
        )
    }

    private fun stage(completed: UInt = 0u, active: UInt = 0u, queued: UInt = 0u, held: UInt = 0u) =
        StageProgress(completed, active, queued, held)

    @Test
    fun queueProgressHidesDeterminateBarWithoutSignalsAndExcludesHeld() {
        val noSignal = QueueProgress(
            completed = 0u, active = 1u, queued = 19u, held = 2u,
            progress = 0.0f, etaMs = null,
            transcribe = stage(active = 1u, queued = 19u, held = 2u),
            summarize = stage(), note = stage(),
            activeJobs = listOf(ActiveJob("a1", "transcribe", "r1", 1_000L, null, 60_000L)),
        )
        assertEquals(20, noSignal.batchTotal())
        assertEquals(true, noSignal.hasActiveBatch())
        assertNull(noSignal.determinateProgress())

        val withActiveProgress = noSignal.copy(
            progress = 0.025f,
            activeJobs = listOf(ActiveJob("a1", "transcribe", "r1", 1_000L, 0.5f, 60_000L)),
        )
        assertEquals(0.025f, withActiveProgress.determinateProgress())
        assertEquals(2, queueProgressPercent(0.025f))
        assertEquals(99, queueProgressPercent(0.999f))
        assertEquals(100, queueProgressPercent(1.2f))

        val withCompleted = noSignal.copy(completed = 7u, active = 1u, queued = 12u, progress = 0.35f)
        assertEquals(20, withCompleted.batchTotal())
        assertEquals(0.35f, withCompleted.determinateProgress())

        val onlyHeld = QueueProgress(
            completed = 0u, active = 0u, queued = 0u, held = 3u,
            progress = null, etaMs = null,
            transcribe = stage(held = 3u), summarize = stage(), note = stage(),
            activeJobs = emptyList(),
        )
        assertEquals(false, onlyHeld.hasActiveBatch())
        assertNull(onlyHeld.determinateProgress())
        assertEquals(1_000L, queueEtaDisplayMs(250L))
        assertEquals(0L, queueEtaDisplayMs(0L))
    }

    @Test
    fun onlyStoppedRecordingsWithoutSpeechAreDeletedTogether() {
        val silent = "no speech was recognized"
        val jobs = listOf(
            job("silent", silent, true), job("retrying", silent), job("failed", "timeout: global", true), job("new", null),
        ).map { it.copy(target = it.id) }
        assertEquals(listOf("silent"), silentRecordings(jobs))
    }

    private fun task(id: String, due: Long?, created: Long = 0, done: Boolean = false) =
        Task(id, id, null, due, created, null, done, 0)

    @Test
    fun pendingTasksAreOrderedByDueDateThenNewest() {
        val tasks = listOf(
            task("old", null, 1), task("new", null, 2), task("later", 20), task("sooner", 10), task("done", 1, done = true),
        )
        assertEquals(listOf("sooner", "later", "new", "old"), pendingOrder(tasks).map { it.id })
    }

    @Test
    fun aPickedDateStaysThatDateInAnyZone() {
        val day = dateUtcMs(LocalDate.of(2026, 3, 8))
        for (zone in listOf("Asia/Seoul", "America/Los_Angeles", "Pacific/Kiritimati").map(ZoneId::of)) {
            val at = java.time.Instant.ofEpochMilli(dueAt(day, 23, 5, zone)).atZone(zone)
            assertEquals(LocalDate.of(2026, 3, 8), at.toLocalDate())
            assertEquals(23, at.hour)
        }
    }

    @Test
    fun permissionsThatCannotBeAskedAgainAreBlocked() {
        assertEquals(Grant.GRANTED, grantOf(mapOf("a" to true)) { false })
        assertEquals(Grant.DENIED, grantOf(mapOf("a" to true, "b" to false)) { true })
        assertEquals(Grant.BLOCKED, grantOf(mapOf("a" to false, "b" to false)) { it == "a" })
    }

    @Test
    fun eachAndroidVersionIsAskedOnlyForWhatItHas() {
        fun names(need: Need, sdk: Int) = need.permissions(sdk).map { it.substringAfterLast('.') }
        assertEquals(listOf("ACCESS_FINE_LOCATION"), names(Need.BLUETOOTH, 30))
        assertEquals(listOf("BLUETOOTH_SCAN", "BLUETOOTH_CONNECT"), names(Need.BLUETOOTH, 31))
        assertEquals(emptyList<String>(), names(Need.NOTIFICATIONS, 32))
        assertEquals(listOf("POST_NOTIFICATIONS"), names(Need.NOTIFICATIONS, 33))
        for (sdk in listOf(29, 37)) assertEquals(listOf("RECORD_AUDIO"), names(Need.MICROPHONE, sdk))
    }

    @Test
    fun theBatteryGuideFollowsTheMaker() {
        for ((name, vendor) in listOf(
            "samsung" to Vendor.SAMSUNG, " Xiaomi " to Vendor.XIAOMI, "Redmi" to Vendor.XIAOMI, "POCO" to Vendor.XIAOMI,
            "blackshark" to Vendor.XIAOMI, "HONOR" to Vendor.HUAWEI, "HUAWEI" to Vendor.HUAWEI, "OnePlus" to Vendor.ONEPLUS,
            "realme" to Vendor.REALME, "OPPO" to Vendor.OPPO, "vivo" to Vendor.VIVO, "Google" to Vendor.GOOGLE,
            "LENOVO" to Vendor.OTHER, "" to Vendor.OTHER, null to Vendor.OTHER,
        )) assertEquals("$name", vendor, Vendor.of(name))
    }

    /** 린트의 `HardcodedText`는 XML만 본다. 화면 코드의 고정 문장은 여기서 찾는다. */
    @Test
    fun screensHaveNoHardcodedText() {
        val shown = Regex("""(?:\bText\(|\bHint\(|\bLine\(|\bPlaceholder\([^"\n]*|contentDescription = |\b(?:label|title|text|detail) = )\s*"([^"]*)"""")
        fun found(code: String) = shown.findAll(code)
            .map { it.groupValues[1].replace(Regex("""\$\{[^}]*}|\$\w+"""), "") }
            .filter { text -> text.any(Char::isLetter) }.toList()
        assertEquals(listOf("Save", "저장"), found("Text(\"Save\") Text(stringResource(id)) Hint(\"저장\") Text(\"\$who: \${it.text}\")"))
        val files = java.io.File("src/main/kotlin").walk().filter { it.extension == "kt" }.toList()
        assertEquals(true, files.size > 40)
        assertEquals(emptyList<String>(), files.flatMap { file -> found(file.readText()).map { "${file.name}: $it" } })
    }

    @Test
    fun totalsCountWordsTimeAndTheLastWeek() {
        val day = 86_400_000L
        val now = 100 * day
        fun conversation(at: Long, vararg segments: Segment) =
            Conversation("$at", at, "", "", segments.toList(), null, null, null, emptyList(), false, emptyMap())
        val totals = totals(
            sequenceOf(
                conversation(
                    now - day,
                    Segment("두 단어", 0, 0.0, 2.0, false, null, null, null, userEdited = false),
                    Segment(" one ", 1, 2.0, 5.5, false, null, null, null, userEdited = false),
                ),
                conversation(now - 8 * day),
            ),
            listOf(Memory("m", "x", "general", 0, null)),
            listOf(task("a", null), task("b", null, done = true)),
            now,
        )
        assertEquals(2, totals.conversations)
        assertEquals(1, totals.thisWeek)
        assertEquals(5_500, totals.recordedMs)
        assertEquals(3, totals.words)
        assertEquals(now - 8 * day, totals.first)
        assertEquals(1, totals.completedTasks)
    }

    @Test
    fun costsAreNeverRoundedDownToFree() {
        assertEquals("—", money(null))
        assertEquals("$0.00", money(0.0))
        assertEquals("< $0.01", money(0.004))
        assertEquals("$1.24", money(1.236))
    }

    @Test
    fun timelineRangesKeepSecondsHandleZeroAndMidnightCrossing() {
        val zone = ZoneOffset.UTC
        val start = LocalDateTime.of(2026, 12, 31, 14, 5, 12).toInstant(zone).toEpochMilli()
        assertEquals("14:05:12", formatTimeSeconds(start, zone))
        assertEquals("14:05:12–14:18:40", formatTimeRange(start, 808_000L, zone))
        assertEquals("14:05:12", formatTimeRange(start, 0L, zone))
        assertEquals("14:05:12", formatTimeRange(start, -5_000L, zone))

        val night = LocalDateTime.of(2026, 12, 31, 23, 55, 10).toInstant(zone).toEpochMilli()
        assertEquals("23:55:10–00:12:05", formatTimeRange(night, 1_015_000L, zone))
    }

    @Test
    fun segmentTimestampsAndDurationFallBackCleanlyWhenStartAtIsMissing() {
        val created = 1_700_000_000_000L
        val withStartAt = Segment("a", 0, 1.5, 4.0, false, created + 5_200L, created + 8_900L, null, userEdited = false)
        val missingStartAt = Segment("b", 1, 12.6, 20.4, false, null, null, null, userEdited = false)
        val nonFinite = Segment("c", 0, Double.NaN, 2.0, false, null, null, null, userEdited = false)

        assertEquals(created + 5_200L, segmentTimestampMs(created, withStartAt))
        assertEquals(created + 12_600L, segmentTimestampMs(created, missingStartAt))
        assertNull(segmentTimestampMs(created, nonFinite))

        fun conversation(vararg segments: Segment) =
            Conversation("c", created, "", "", segments.toList(), null, null, null, emptyList(), false, emptyMap())
        assertEquals(0L, conversationDurationMs(conversation()))
        assertEquals(8_900L, conversationDurationMs(conversation(withStartAt)))
        assertEquals(7_800L, conversationDurationMs(conversation(missingStartAt)))
    }

    @Test
    fun buttonActionDefaultsResetAndLabelsAreDistinct() {
        assertEquals(ButtonAction.ASK, DEFAULT_SINGLE_TAP_ACTION)
        assertEquals(ButtonAction.SAVE_CONVERSATION, DEFAULT_DOUBLE_TAP_ACTION)
        assertEquals(true, settings.hasDefaultButtonActions())

        val changed = settings.copy(
            buttonSingleTap = ButtonAction.TOGGLE_RECORDING,
            buttonDoubleTap = ButtonAction.NONE,
        )
        assertEquals(false, changed.hasDefaultButtonActions())
        val restored = changed.resetButtonActions()
        assertEquals(true, restored.hasDefaultButtonActions())
        assertEquals(ButtonAction.ASK, restored.buttonSingleTap)
        assertEquals(ButtonAction.SAVE_CONVERSATION, restored.buttonDoubleTap)

        val onlyDoubleChanged = settings.copy(buttonDoubleTap = ButtonAction.ASK)
        assertEquals(false, onlyDoubleChanged.hasDefaultButtonActions())

        val onlySourceChanged = settings.copy(buttonToggleSource = BUTTON_TOGGLE_SOURCE_PHONE_MIC)
        assertEquals(false, onlySourceChanged.hasDefaultButtonActions())
        val restoredSource = onlySourceChanged.resetButtonActions()
        assertEquals(true, restoredSource.hasDefaultButtonActions())
        assertEquals(BUTTON_TOGGLE_SOURCE_OMI, restoredSource.buttonToggleSource)

        assertEquals(4, ButtonAction.entries.map { it.label() }.toSet().size)
        assertEquals(4, ButtonAction.entries.map { it.description() }.toSet().size)

        // Omi 버튼 토글 입력 소스 파싱·직렬화·결과 판별(위젯 소스와 독립).
        assertEquals(uniffi.weft.Source.OMI, parseButtonToggleSource(""))
        assertEquals(uniffi.weft.Source.OMI, parseButtonToggleSource("omi"))
        assertEquals(uniffi.weft.Source.OMI, parseButtonToggleSource("unknown"))
        assertEquals(uniffi.weft.Source.PHONE_MIC, parseButtonToggleSource("phone_mic"))
        assertEquals(uniffi.weft.Source.PHONE_MIC, parseButtonToggleSource(" PHONE_MIC "))
        assertEquals(BUTTON_TOGGLE_SOURCE_OMI, buttonToggleSourceValue(uniffi.weft.Source.OMI))
        assertEquals(BUTTON_TOGGLE_SOURCE_PHONE_MIC, buttonToggleSourceValue(uniffi.weft.Source.PHONE_MIC))

        assertEquals(ToggleOutcome.STOPPED, resolveToggleOutcome(wasRunning = true, problem = null))
        assertEquals(ToggleOutcome.STOPPED, resolveToggleOutcome(wasRunning = true, problem = SessionProblem.ServiceBlocked))
        assertEquals(ToggleOutcome.STARTED, resolveToggleOutcome(wasRunning = false, problem = null))
        assertEquals(ToggleOutcome.FAILED, resolveToggleOutcome(wasRunning = false, problem = SessionProblem.ServiceBlocked))
        assertEquals(ToggleOutcome.FAILED, resolveToggleOutcome(wasRunning = false, problem = SessionProblem.MicrophonePermission))
    }

    @Test
    fun serverProfileHelpersMigrateDisplayReorderMirrorAndRemove() {
        val legacy = settings.copy(serverUrl = " https://mac.example:7443/ ")
        val migrated = effectiveServers(legacy)
        assertEquals(listOf(ServerProfile(DEFAULT_SERVER_ID, "", "https://mac.example:7443", true)), migrated)
        assertEquals("mac.example:7443", migrated.single().displayLabel())
        assertEquals("mac.example", ServerProfile("s1", "", "https://mac.example", true).displayLabel())
        assertEquals("Mac mini", ServerProfile("s1", "Mac mini", "https://mac.example", true).displayLabel())
        assertEquals("s1", ServerProfile("s1", "", "", true).displayLabel())

        val id1 = newServerProfileId(migrated)
        assertEquals(true, isValidServerId(id1))
        val mac = ServerProfile("mac", "Mac mini", "https://mac.example:7443/", true)
        val linux = ServerProfile("linux", "Linux", "https://linux.example:7443", true)
        val withTwo = settings.withServers(listOf(mac, linux))
        assertEquals("https://mac.example:7443", withTwo.serverUrl)
        assertEquals(listOf("mac", "linux"), withTwo.servers.map { it.id })

        val moved = withTwo.servers.moveServer("linux", -1)
        assertEquals(listOf("linux", "mac"), moved.map { it.id })
        assertEquals(moved, moved.moveServer("linux", -1))
        assertEquals(moved, moved.moveServer("mac", 1))
        assertEquals(moved, moved.moveServer("missing", 1))

        val disabledFirst = moved.updateServer("linux") { it.copy(enabled = false) }
        assertEquals("https://mac.example:7443", mirrorServerUrl(disabledFirst))
        assertEquals(listOf("mac"), disabledFirst.activeServers().map { it.id })

        val allDisabled = disabledFirst.updateServer("mac") { it.copy(enabled = false) }
        assertEquals("https://linux.example:7443", mirrorServerUrl(allDisabled))

        val cleared = withTwo.withServers(withTwo.servers.removeServer("mac").removeServer("linux"))
        assertEquals(emptyList<ServerProfile>(), cleared.servers)
        assertEquals("", cleared.serverUrl)
    }

    @Test
    fun fallbackHelpersCleanOrderAndDetectCloudUsage() {
        val cleaned = cleanFallbacks(Backend.SERVER, listOf(Backend.SERVER, Backend.CLOUD, Backend.CLOUD, Backend.ON_DEVICE))
        assertEquals(listOf(Backend.CLOUD, Backend.ON_DEVICE), cleaned)
        assertEquals(emptyList<Backend>(), availableFallbacks(Backend.SERVER, cleaned))
        assertEquals(listOf(Backend.ON_DEVICE, Backend.CLOUD), cleaned.moveFallback(Backend.ON_DEVICE, -1))
        assertEquals(listOf(Backend.ON_DEVICE), availableFallbacks(Backend.SERVER, listOf(Backend.CLOUD)))

        val config = settings.copy(
            stt = Backend.SERVER,
            llm = Backend.ON_DEVICE,
            sttFallbacks = listOf(Backend.CLOUD),
            llmFallbacks = emptyList(),
        )
        assertEquals(listOf(Backend.SERVER, Backend.CLOUD), config.sttCandidates())
        assertEquals(listOf(Backend.ON_DEVICE), config.llmCandidates())
        assertEquals(true, config.usesBackend(Backend.SERVER))
        assertEquals(true, config.usesCloudStt())
        assertEquals(false, config.usesCloudLlm())
        assertEquals(true, config.hasCloudFallback())
        assertEquals(false, settings.hasCloudFallback())
        assertEquals(false, cloudLlmComplete(settings.copy(cloudLlm = CloudLlm.OPEN_AI), setOf(SecretKey.GEMINI)))
        assertEquals(true, cloudLlmComplete(settings.copy(cloudLlm = CloudLlm.OPEN_AI), setOf(SecretKey.OPEN_AI)))
    }

    @Test
    fun gapsReflectMultiServerStatesAndNonBlockingFallbacks() {
        val mac = ServerProfile("mac", "Mac", "https://mac.example", true)
        val linux = ServerProfile("linux", "Linux", "https://linux.example", true)

        val disabledOnly = settings.copy(
            stt = Backend.SERVER,
            llm = Backend.ON_DEVICE,
            servers = listOf(mac.copy(enabled = false)),
        )
        val disabledGaps = gaps(disabledOnly, emptySet(), emptySet()) { true }
        assertEquals(listOf(Gap.SERVER_NONE_ACTIVE), disabledGaps)
        assertEquals(true, disabledGaps.single().blocksSpeech)

        val partial = settings.copy(
            stt = Backend.SERVER,
            llm = Backend.ON_DEVICE,
            servers = listOf(mac, linux),
        )
        val partialGaps = gaps(partial, emptySet(), setOf("mac")) { true }
        assertEquals(listOf(Gap.SERVER_PARTIAL_TOKEN), partialGaps)
        assertEquals(false, partialGaps.single().blocksSpeech)
        assertEquals(listOf(Gap.SERVER_TOKEN), gaps(partial, emptySet(), emptySet()) { true })

        val fallbacksMissing = settings.copy(
            stt = Backend.ON_DEVICE,
            llm = Backend.ON_DEVICE,
            sttFallbacks = listOf(Backend.CLOUD, Backend.SERVER),
            llmFallbacks = listOf(Backend.CLOUD, Backend.SERVER),
            cloudLlm = CloudLlm.CUSTOM,
        )
        val fallbackGaps = gaps(fallbacksMissing, emptySet(), emptySet()) { true }
        assertEquals(
            listOf(Gap.FALLBACK_STT_KEY, Gap.FALLBACK_SERVER, Gap.FALLBACK_LLM_ADDRESS),
            fallbackGaps,
        )
        assertEquals(false, fallbackGaps.any { it.blocksSpeech })

        val onDeviceFallbackMissing = settings.copy(
            stt = Backend.CLOUD,
            llm = Backend.CLOUD,
            sttFallbacks = listOf(Backend.ON_DEVICE),
            llmFallbacks = listOf(Backend.ON_DEVICE),
        )
        assertEquals(
            listOf(Gap.FALLBACK_STT_MODEL, Gap.FALLBACK_LLM_MODEL),
            gaps(onDeviceFallbackMissing, setOf(SecretKey.GEMINI), emptySet()) { false },
        )
    }

    @Test
    fun overloadedAndModelNotReadyErrorsHaveDedicatedTexts() {
        assertEquals(
            Problem(R.string.failure_overloaded, "mac: HTTP 503 overloaded"),
            Failure(FailureKind.RETRYABLE, "mac: HTTP 503 overloaded").problem(),
        )
        assertEquals(
            Problem(R.string.failure_model_not_ready, "HTTP 503 model_not_ready"),
            Failure(FailureKind.RETRYABLE, "HTTP 503 model_not_ready").problem(),
        )
        assertEquals(
            Problem(R.string.failure_no_server_profile),
            Failure(FailureKind.NOT_CONFIGURED, "server profile").problem(),
        )
        assertEquals(
            Problem(R.string.queue_overloaded_reason, "HTTP 503 overloaded"),
            job("j1", "HTTP 503 overloaded").problem(),
        )
        assertEquals(
            Problem(R.string.queue_model_not_ready_reason, "HTTP 503 model_not_ready"),
            job("j2", "HTTP 503 model_not_ready").problem(),
        )
    }

    @Test
    fun downloadCatalogCombinesAllPacksWhilePlatformCatalogStaysSeparate() {
        val allIds = DOWNLOAD_CATALOG.map { it.id }
        assertEquals(allIds.size, allIds.toSet().size)
        assertEquals((CATALOG + TINYASR_CATALOG + DIARIZATION_CATALOG).map { it.id }, allIds)
        assertEquals(38, TINYASR_PACK_SPECS.size)
        assertEquals(40, TINYASR_CATALOG.size)
        assertEquals(38, TINYASR_LANGUAGE_PACK_IDS.size)
        assertEquals(38, TINYASR_PACK_LANGS.size)
        assertEquals(
            listOf(TINYASR_KO_ID, TINYASR_EN_ID, TINYASR_JA_ID, TINYASR_ZH_ID),
            TINYASR_PRIMARY_PACK_IDS,
        )
        assertEquals(
            TINYASR_PACK_SPECS.map { it.id }.toSet() + setOf(TINYASR_LID_ID, TINYASR_VAD_ID),
            TINYASR_CATALOG.map { it.id }.toSet(),
        )
        val hex64 = Regex("^[0-9a-f]{64}$")
        val pinnedPrefix = "https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models/"
        val files = TINYASR_CATALOG.flatMap { it.files }
        assertEquals(40, files.size)
        assertEquals(40, files.map { it.url }.toSet().size)
        for (spec in TINYASR_PACK_SPECS) {
            assertEquals(true, hex64.matches(spec.sha256))
            assertEquals(true, spec.gzBytes > 0L)
            assertEquals(true, spec.unpackedBytes > spec.gzBytes)
            assertEquals(true, spec.langs.isNotEmpty())
            assertEquals(true, !tinyAsrPackLabel(spec.id).isNullOrBlank())
        }
        for (file in files) {
            assertEquals(true, file.url.startsWith(pinnedPrefix))
            assertEquals(true, hex64.matches(file.sha256))
            assertEquals(true, file.bytes > 0L)
        }
        assertEquals(emptyList<String>(), CATALOG.map { it.id }.filter(::isTinyAsrModelId))
        assertEquals(
            emptyList<String>(),
            CATALOG.flatMap { it.installs.keys }.filter { it.endsWith(".tzf") },
        )
    }

    @Test
    fun tinyAsrLanguageMappingStatusAndRequiredExtrasMatchCoreContract() {
        assertEquals(TINYASR_KO_ID, tinyAsrPackIdForLanguage("ko"))
        assertEquals(TINYASR_KO_ID, tinyAsrPackIdForLanguage("ko-KR"))
        assertEquals(TINYASR_EN_ID, tinyAsrPackIdForLanguage("en_US"))
        assertEquals(TINYASR_EN_ID, tinyAsrPackIdForLanguage("ru"))
        assertEquals(TINYASR_JA_ID, tinyAsrPackIdForLanguage("ja"))
        assertEquals(TINYASR_ZH_ID, tinyAsrPackIdForLanguage("zh-CN"))
        assertEquals("tinyasr-fr-de", tinyAsrPackIdForLanguage("fr"))
        assertEquals("tinyasr-nl-sv-no-da-is-af", tinyAsrPackIdForLanguage("nb-NO"))
        assertEquals("tinyasr-nl-sv-no-da-is-af", tinyAsrPackIdForLanguage("nn"))
        assertEquals(
            listOf(TINYASR_EN_ID, "tinyasr-en-es-it-pt", "tinyasr-en-fa", "tinyasr-en-km"),
            tinyAsrPackIdsForLanguage("en"),
        )
        assertEquals(
            listOf("tinyasr-bn", "tinyasr-gu-bn-pa-si-or-as"),
            tinyAsrPackIdsForLanguage("bn"),
        )
        assertEquals(
            listOf("tinyasr-fa", "tinyasr-en-fa"),
            tinyAsrPackIdsForLanguage("fa"),
        )
        assertNull(tinyAsrPackIdForLanguage("xx"))
        assertNull(tinyAsrPackIdForLanguage(""))

        assertEquals(TinyAsrStatus.MISSING_PACK, tinyAsrStatus("", emptyMap()))
        assertEquals(TinyAsrStatus.MISSING_VAD, tinyAsrStatus("ko", mapOf(TINYASR_KO_ID to ModelState.Ready)))
        assertEquals(
            TinyAsrStatus.READY,
            tinyAsrStatus("", mapOf(TINYASR_KO_ID to ModelState.Ready, TINYASR_VAD_ID to ModelState.Ready)),
        )
        assertEquals(
            TinyAsrStatus.MISSING_PACK,
            tinyAsrStatus("ja", mapOf(TINYASR_KO_ID to ModelState.Ready, TINYASR_VAD_ID to ModelState.Ready)),
        )
        val twoPacksNoLid = mapOf(
            TINYASR_KO_ID to ModelState.Ready,
            TINYASR_EN_ID to ModelState.Ready,
            TINYASR_VAD_ID to ModelState.Ready,
        )
        assertEquals(TinyAsrStatus.MISSING_LID, tinyAsrStatus("", twoPacksNoLid))
        assertEquals(TinyAsrStatus.READY, tinyAsrStatus("ko", twoPacksNoLid))
        assertEquals(TinyAsrStatus.READY, tinyAsrStatus("", twoPacksNoLid + (TINYASR_LID_ID to ModelState.Ready)))
        assertEquals(TinyAsrStatus.MISSING_PACK, tinyAsrStatus("fr", twoPacksNoLid))
        assertEquals(TinyAsrStatus.UNSUPPORTED_LANGUAGE, tinyAsrStatus("xx", twoPacksNoLid))

        // 중복 언어 대체 팩만 설치되어 있어도 READY로 판정한다.
        assertEquals(
            TinyAsrStatus.READY,
            tinyAsrStatus("bn", mapOf("tinyasr-gu-bn-pa-si-or-as" to ModelState.Ready, TINYASR_VAD_ID to ModelState.Ready)),
        )
        assertEquals(
            TinyAsrStatus.READY,
            tinyAsrStatus("fa", mapOf("tinyasr-en-fa" to ModelState.Ready, TINYASR_VAD_ID to ModelState.Ready)),
        )
        assertEquals(
            TinyAsrStatus.READY,
            tinyAsrStatus("en", mapOf("tinyasr-en-es-it-pt" to ModelState.Ready, TINYASR_VAD_ID to ModelState.Ready)),
        )
        assertEquals(
            TinyAsrStatus.READY,
            tinyAsrStatus("nb", mapOf("tinyasr-nl-sv-no-da-is-af" to ModelState.Ready, TINYASR_VAD_ID to ModelState.Ready)),
        )

        assertEquals(listOf(TINYASR_VAD_ID), requiredTinyAsrExtras(TINYASR_KO_ID, emptyMap(), ""))
        assertEquals(
            listOf(TINYASR_VAD_ID, TINYASR_LID_ID),
            requiredTinyAsrExtras("tinyasr-fr-de", mapOf(TINYASR_KO_ID to ModelState.Ready), ""),
        )
        assertEquals(
            listOf(TINYASR_LID_ID),
            requiredTinyAsrExtras(
                TINYASR_EN_ID,
                mapOf(TINYASR_KO_ID to ModelState.Ready, TINYASR_VAD_ID to ModelState.Ready),
                "",
            ),
        )
        assertEquals(
            emptyList<String>(),
            requiredTinyAsrExtras(
                TINYASR_EN_ID,
                mapOf(TINYASR_KO_ID to ModelState.Ready, TINYASR_VAD_ID to ModelState.Ready),
                "ko",
            ),
        )
        assertEquals(
            emptyList<String>(),
            requiredTinyAsrExtras(
                TINYASR_EN_ID,
                mapOf(
                    TINYASR_KO_ID to ModelState.Ready,
                    TINYASR_VAD_ID to ModelState.Downloading(1, 2),
                    TINYASR_LID_ID to ModelState.Installing,
                ),
                "",
            ),
        )
        assertEquals(emptyList<String>(), requiredTinyAsrExtras(TINYASR_VAD_ID, emptyMap(), ""))
    }

    @Test
    fun tinyAsrPackSearchMatchesNativeEnglishKoreanAndIsoCodes() {
        assertEquals(true, tinyAsrPackMatchesQuery("tinyasr-fr-de", ""))
        assertEquals(true, tinyAsrPackMatchesQuery("tinyasr-fr-de", "french"))
        assertEquals(true, tinyAsrPackMatchesQuery("tinyasr-fr-de", "français"))
        assertEquals(true, tinyAsrPackMatchesQuery("tinyasr-fr-de", "독일어"))
        assertEquals(true, tinyAsrPackMatchesQuery("tinyasr-fr-de", "fr de"))
        assertEquals(true, tinyAsrPackMatchesQuery("tinyasr-nl-sv-no-da-is-af", "nb"))
        assertEquals(true, tinyAsrPackMatchesQuery("tinyasr-nl-sv-no-da-is-af", "nn"))
        assertEquals(true, tinyAsrPackMatchesQuery("tinyasr-yue", "cantonese"))
        assertEquals(true, tinyAsrPackMatchesQuery("tinyasr-en-es-it-pt", "es-it"))
        assertEquals(false, tinyAsrPackMatchesQuery("tinyasr-fr-de", "japanese"))
        assertEquals(false, tinyAsrPackMatchesQuery("tinyasr-missing", "fr"))
    }

    @Test
    fun gapsAndChoiceHelpersReflectTinyAsrLegacyNemotronAndJaZhLanguages() {
        val tinyAsrSettings = settings.copy(stt = Backend.ON_DEVICE, llm = Backend.CLOUD, onDeviceSttModel = TINYASR_MODEL_ID)
        val secrets = setOf(SecretKey.GEMINI)

        assertEquals(
            listOf(Gap.STT_MODEL),
            gaps(tinyAsrSettings, secrets, tinyAsrStatus = TinyAsrStatus.MISSING_PACK) { true },
        )
        assertEquals(
            listOf(Gap.STT_VAD_MODEL),
            gaps(tinyAsrSettings, secrets, tinyAsrStatus = TinyAsrStatus.MISSING_VAD) { true },
        )
        assertEquals(
            listOf(Gap.STT_LID_MODEL),
            gaps(tinyAsrSettings, secrets, tinyAsrStatus = TinyAsrStatus.MISSING_LID) { true },
        )
        assertEquals(
            listOf(Gap.STT_LANGUAGE_UNSUPPORTED),
            gaps(tinyAsrSettings, secrets, tinyAsrStatus = TinyAsrStatus.UNSUPPORTED_LANGUAGE) { true },
        )
        assertEquals(
            emptyList<Gap>(),
            gaps(tinyAsrSettings, secrets, tinyAsrStatus = TinyAsrStatus.READY) { false },
        )

        val fallbackTiny = settings.copy(
            stt = Backend.CLOUD,
            llm = Backend.CLOUD,
            sttFallbacks = listOf(Backend.ON_DEVICE),
            onDeviceSttModel = TINYASR_MODEL_ID,
        )
        val lidFallbackGaps = gaps(fallbackTiny, secrets, tinyAsrStatus = TinyAsrStatus.MISSING_LID) { true }
        assertEquals(listOf(Gap.FALLBACK_STT_LID_MODEL), lidFallbackGaps)
        assertEquals(false, lidFallbackGaps.single().blocksSpeech)

        assertEquals(
            Problem(R.string.failure_no_stt_vad_model),
            Failure(FailureKind.NOT_CONFIGURED, "stt vad model").problem(),
        )
        assertEquals(
            Problem(R.string.failure_no_tinylid_model),
            Failure(FailureKind.NOT_CONFIGURED, "tinylid model").problem(),
        )

        val platform = CATALOG.map { it.info }
        val legacyNemotronReady = mapOf(NEMOTRON_MODEL_ID to ModelState.Ready)
        assertEquals(TINYASR_MODEL_ID, effectiveOnDeviceSttId(platform, ""))
        assertEquals(TINYASR_MODEL_ID, effectiveOnDeviceSttId(emptyList(), ""))
        assertEquals(NEMOTRON_MODEL_ID, effectiveOnDeviceSttId(platform, "", legacyNemotronReady))
        assertEquals(NEMOTRON_MODEL_ID, effectiveOnDeviceSttId(platform, NEMOTRON_MODEL_ID))
        assertEquals(COHERE_NANO_MODEL_ID, effectiveOnDeviceSttId(platform, COHERE_NANO_MODEL_ID))
        assertEquals(SENSE_VOICE_MODEL_ID, effectiveOnDeviceSttId(platform, SENSE_VOICE_MODEL_ID))
        assertEquals(COHERE_NANO_MODEL_ID, effectiveOnDeviceSttId(emptyList(), COHERE_NANO_MODEL_ID))
        assertEquals(SENSE_VOICE_MODEL_ID, effectiveOnDeviceSttId(emptyList(), SENSE_VOICE_MODEL_ID))
        assertEquals(TINYASR_MODEL_ID, effectiveOnDeviceSttId(platform, TINYASR_MODEL_ID))
        assertEquals(TINYASR_MODEL_ID, effectiveOnDeviceSttId(platform, TINYASR_KO_ID))
        assertEquals(listOf("", "ko", "en", "ja", "zh"), SPOKEN_LANGUAGE_CHOICES.map { it.first })

        // 신규 오프라인 STT 모델은 TinyASR 상태와 무관하게 각 모델의 실제 설치 여부만 반영한다.
        val fakeManager = object : ModelManager {
            override val models = platform
            override val states = kotlinx.coroutines.flow.MutableStateFlow<Map<String, ModelState>>(emptyMap())
            override val orphans = kotlinx.coroutines.flow.MutableStateFlow<Map<String, Long>>(emptyMap())
            override fun download(id: String) = Unit
            override fun cancel(id: String) = Unit
            override fun delete(id: String) = Unit
        }
        val onlyNemotronReady = mapOf(NEMOTRON_MODEL_ID to ModelState.Ready)
        assertEquals(true, fakeManager.isReady(ModelKind.STT, NEMOTRON_MODEL_ID, onlyNemotronReady))
        assertEquals(false, fakeManager.isReady(ModelKind.STT, COHERE_NANO_MODEL_ID, onlyNemotronReady))
        assertEquals(false, fakeManager.isReady(ModelKind.STT, SENSE_VOICE_MODEL_ID, onlyNemotronReady))
        assertEquals(Gap.STT_MODEL, onDeviceSttGap(COHERE_NANO_MODEL_ID, TinyAsrStatus.MISSING_PACK, fallback = false) { false })
        assertEquals(Gap.FALLBACK_STT_MODEL, onDeviceSttGap(SENSE_VOICE_MODEL_ID, TinyAsrStatus.UNSUPPORTED_LANGUAGE, fallback = true) { false })
        assertNull(onDeviceSttGap(COHERE_NANO_MODEL_ID, TinyAsrStatus.MISSING_PACK, fallback = false) { true })
        assertNull(onDeviceSttGap(SENSE_VOICE_MODEL_ID, TinyAsrStatus.MISSING_VAD, fallback = true) { true })

        val cohereSelected = settings.copy(stt = Backend.ON_DEVICE, llm = Backend.CLOUD, onDeviceSttModel = COHERE_NANO_MODEL_ID)
        assertEquals(
            listOf(Gap.STT_MODEL),
            gaps(cohereSelected, secrets, tinyAsrStatus = TinyAsrStatus.MISSING_PACK) { kind ->
                kind == ModelKind.STT && fakeManager.isReady(kind, cohereSelected.onDeviceSttModel, onlyNemotronReady)
            },
        )
        val senseReady = mapOf(SENSE_VOICE_MODEL_ID to ModelState.Ready)
        val senseSelected = settings.copy(stt = Backend.ON_DEVICE, llm = Backend.CLOUD, onDeviceSttModel = SENSE_VOICE_MODEL_ID)
        assertEquals(
            emptyList<Gap>(),
            gaps(senseSelected, secrets, tinyAsrStatus = TinyAsrStatus.MISSING_PACK) { kind ->
                kind == ModelKind.STT && fakeManager.isReady(kind, senseSelected.onDeviceSttModel, senseReady)
            },
        )

        // 미설치 경고 카드 문구는 실제 선택된 온디바이스 STT 모델명을 포함한다.
        assertEquals("TinyASR", onDeviceSttDisplayName(TINYASR_MODEL_ID, platform))
        assertEquals("TinyASR", onDeviceSttDisplayName(TINYASR_KO_ID, platform))
        assertEquals("Cohere Transcribe 2.0 Nano", onDeviceSttDisplayName(COHERE_NANO_MODEL_ID, platform))
        assertEquals("SenseVoice Small", onDeviceSttDisplayName(SENSE_VOICE_MODEL_ID, platform))
        assertEquals("Nemotron 3.5", onDeviceSttDisplayName(NEMOTRON_MODEL_ID, platform))
        assertEquals("TinyASR", onDeviceSttDisplayName("", platform))
        assertEquals("TinyASR", onDeviceSttDisplayName("", emptyList()))
        assertEquals("Nemotron 3.5", onDeviceSttDisplayName("", platform, legacyNemotronReady))
        assertNull(onDeviceSttDisplayName("unknown-stt", emptyList()))
        assertEquals(
            GapMessage(R.string.gap_stt_model_named, "TinyASR"),
            Gap.STT_MODEL.message(tinyAsrSettings, platform),
        )
        assertEquals(
            GapMessage(R.string.gap_stt_model_named, "TinyASR"),
            Gap.STT_MODEL.message(settings.copy(onDeviceSttModel = ""), emptyList()),
        )
        assertEquals(
            GapMessage(R.string.gap_fallback_stt_model_named, "TinyASR"),
            Gap.FALLBACK_STT_MODEL.message(settings.copy(onDeviceSttModel = ""), emptyList()),
        )
        assertEquals(
            GapMessage(R.string.gap_stt_model_named, "Nemotron 3.5"),
            Gap.STT_MODEL.message(settings.copy(onDeviceSttModel = ""), platform, legacyNemotronReady),
        )
        assertEquals(
            GapMessage(R.string.gap_stt_model_named, "Cohere Transcribe 2.0 Nano"),
            Gap.STT_MODEL.message(cohereSelected, platform),
        )
        assertEquals(
            GapMessage(R.string.gap_stt_model_named, "SenseVoice Small"),
            Gap.STT_MODEL.message(senseSelected, platform),
        )
        assertEquals(
            GapMessage(R.string.gap_stt_model_named, "Nemotron 3.5"),
            Gap.STT_MODEL.message(settings.copy(onDeviceSttModel = NEMOTRON_MODEL_ID), platform),
        )
        assertEquals(
            GapMessage(R.string.gap_fallback_stt_model_named, "Cohere Transcribe 2.0 Nano"),
            Gap.FALLBACK_STT_MODEL.message(cohereSelected, platform),
        )
        assertEquals(
            GapMessage(R.string.failure_no_stt_model),
            Gap.STT_MODEL.message(settings.copy(onDeviceSttModel = "unknown-stt"), emptyList()),
        )
        assertEquals(
            GapMessage(R.string.gap_fallback_stt_model),
            Gap.FALLBACK_STT_MODEL.message(settings.copy(onDeviceSttModel = "unknown-stt"), emptyList()),
        )
        assertEquals(
            GapMessage(R.string.failure_no_llm_model),
            Gap.LLM_MODEL.message(cohereSelected, platform),
        )
    }

    @Test
    fun replacementRuleHelpersAddEditRemoveValidateAndSort() {
        val initial = emptyList<ReplacementRule>()
        assertEquals(ReplacementDraftIssue.EMPTY_FROM, validateReplacementDraft(initial, "   "))
        assertNull(validateReplacementDraft(initial, "리버오미"))

        val added = addReplacementRule(initial, " 리버오미 ", " LibreOmi ", ignoreCase = true)
        assertEquals(listOf(ReplacementRule("리버오미", "LibreOmi", true)), added)

        // 대소문자 무시 중복 방지 및 빈 from 무시
        assertEquals(added, addReplacementRule(added, " ", "X"))
        val withLatin = addReplacementRule(added, "omi", "Omi", ignoreCase = true)
        assertEquals(ReplacementDraftIssue.DUPLICATE_FROM, validateReplacementDraft(withLatin, " OMI "))
        assertEquals(withLatin, addReplacementRule(withLatin, "OMI", "Other"))

        // 편집 시 자기 자신의 from(대소문자 변경 포함)은 허용하고 다른 규칙과 겹치면 막는다.
        assertNull(validateReplacementDraft(withLatin, "OMI", editingIndex = 1))
        assertEquals(ReplacementDraftIssue.DUPLICATE_FROM, validateReplacementDraft(withLatin, "리버오미", editingIndex = 1))
        val edited = updateReplacementRule(withLatin, 1, "OMI", "Omi Device", ignoreCase = false)
        assertEquals(ReplacementRule("OMI", "Omi Device", false), edited[1])
        assertEquals(edited, updateReplacementRule(edited, 1, "리버오미", "Bad", ignoreCase = true))
        assertEquals(edited, updateReplacementRule(edited, 99, "x", "y", ignoreCase = true))

        // 긴 표현 우선 정렬(원래 인덱스 유지)
        val unsorted = listOf(
            ReplacementRule("ai", "AI", true),
            ReplacementRule("libre omi", "LibreOmi", true),
            ReplacementRule("omi", "Omi", true),
        )
        val sorted = sortedReplacementEntries(unsorted)
        assertEquals(listOf(1, 2, 0), sorted.map { it.index })
        assertEquals(listOf("libre omi", "omi", "ai"), sorted.map { it.value.from })

        // 삭제 및 범위 밖 인덱스 무시
        val removed = removeReplacementRule(edited, 0)
        assertEquals(listOf(ReplacementRule("OMI", "Omi Device", false)), removed)
        assertEquals(removed, removeReplacementRule(removed, 5))

        // 최대 개수 제한(500건)
        val full = (0 until MAX_REPLACEMENT_RULES).map { ReplacementRule("w$it", "r$it", true) }
        assertEquals(ReplacementDraftIssue.LIMIT_REACHED, validateReplacementDraft(full, "extra"))
        assertNull(validateReplacementDraft(full, "w0", editingIndex = 0))
        assertEquals(full, addReplacementRule(full, "extra", "r"))
    }

    @Test
    fun egressPolicyLocksDisallowedBackendsAndReportsPolicyGaps() {
        assertEquals(true, EgressPolicy.STANDARD.allowsBackend(Backend.ON_DEVICE))
        assertEquals(true, EgressPolicy.STANDARD.allowsBackend(Backend.CLOUD))
        assertEquals(true, EgressPolicy.STANDARD.allowsBackend(Backend.SERVER))
        assertEquals(true, EgressPolicy.STANDARD.allowsBackend(Backend.DISABLED))
        assertNull(EgressPolicy.STANDARD.backendLockReason(Backend.CLOUD))
        assertNull(EgressPolicy.STANDARD.backendLockReason(Backend.SERVER))

        assertEquals(true, EgressPolicy.PRIVATE_ONLY.allowsBackend(Backend.ON_DEVICE))
        assertEquals(true, EgressPolicy.PRIVATE_ONLY.allowsBackend(Backend.SERVER))
        assertEquals(false, EgressPolicy.PRIVATE_ONLY.allowsBackend(Backend.CLOUD))
        assertEquals(true, EgressPolicy.PRIVATE_ONLY.allowsBackend(Backend.DISABLED))
        assertEquals(R.string.egress_locked_private_only, EgressPolicy.PRIVATE_ONLY.backendLockReason(Backend.CLOUD))
        assertNull(EgressPolicy.PRIVATE_ONLY.backendLockReason(Backend.SERVER))

        assertEquals(true, EgressPolicy.DEVICE_ONLY.allowsBackend(Backend.ON_DEVICE))
        assertEquals(false, EgressPolicy.DEVICE_ONLY.allowsBackend(Backend.SERVER))
        assertEquals(false, EgressPolicy.DEVICE_ONLY.allowsBackend(Backend.CLOUD))
        assertEquals(true, EgressPolicy.DEVICE_ONLY.allowsBackend(Backend.DISABLED))
        assertEquals(R.string.egress_locked_device_only_cloud, EgressPolicy.DEVICE_ONLY.backendLockReason(Backend.CLOUD))
        assertEquals(R.string.egress_locked_device_only_server, EgressPolicy.DEVICE_ONLY.backendLockReason(Backend.SERVER))

        // 정책 전환 시 차단된 후보만 있고 허용된 후보가 없으면 키 누락 대신 정책 차단 Gap을 보고한다.
        val cloudBoth = settings.copy(
            egressPolicy = EgressPolicy.PRIVATE_ONLY,
            stt = Backend.CLOUD,
            llm = Backend.CLOUD,
        )
        assertEquals(listOf(Gap.STT_BLOCKED_BY_POLICY, Gap.LLM_BLOCKED_BY_POLICY), gaps(cloudBoth, emptySet()) { true })

        val serverOnlyDevice = settings.copy(
            egressPolicy = EgressPolicy.DEVICE_ONLY,
            stt = Backend.SERVER,
            llm = Backend.SERVER,
            servers = listOf(ServerProfile("mac", "Mac", "https://mac.example", true)),
        )
        assertEquals(listOf(Gap.STT_BLOCKED_BY_POLICY, Gap.LLM_BLOCKED_BY_POLICY), gaps(serverOnlyDevice, emptySet()) { true })

        // 차단된 예비 경로의 누락 경고는 띄우지 않는다.
        val blockedFallback = settings.copy(
            egressPolicy = EgressPolicy.PRIVATE_ONLY,
            stt = Backend.ON_DEVICE,
            llm = Backend.ON_DEVICE,
            sttFallbacks = listOf(Backend.CLOUD),
            llmFallbacks = listOf(Backend.CLOUD),
        )
        assertEquals(emptyList<Gap>(), gaps(blockedFallback, emptySet()) { true })
        assertEquals(R.string.egress_badge_private_only, EgressPolicy.PRIVATE_ONLY.badgeLabel())
        assertEquals(R.string.egress_badge_device_only, EgressPolicy.DEVICE_ONLY.badgeLabel())
    }

    @Test
    fun disabledLlmProducesNoMissingLlmGapAndIsExcludedFromSttAndFallbacks() {
        assertEquals(listOf(Backend.ON_DEVICE, Backend.CLOUD, Backend.SERVER), sttBackendChoices())
        assertEquals(listOf(Backend.ON_DEVICE, Backend.CLOUD, Backend.SERVER, Backend.DISABLED), llmBackendChoices())
        assertEquals(
            listOf(Backend.CLOUD, Backend.ON_DEVICE),
            cleanFallbacks(Backend.SERVER, listOf(Backend.DISABLED, Backend.CLOUD, Backend.ON_DEVICE)),
        )
        assertEquals(listOf(Backend.CLOUD, Backend.SERVER), availableFallbacks(Backend.ON_DEVICE, emptyList()))

        val transcriptionOnly = settings.copy(
            stt = Backend.ON_DEVICE,
            llm = Backend.DISABLED,
            llmFallbacks = listOf(Backend.CLOUD),
            cloudLlm = CloudLlm.OPEN_AI,
        )
        assertEquals(listOf(Backend.DISABLED), transcriptionOnly.llmCandidates())
        assertEquals(emptyList<Gap>(), gaps(transcriptionOnly, emptySet()) { true })
        assertEquals(listOf(Gap.STT_MODEL), gaps(transcriptionOnly, emptySet()) { false })
        assertEquals(R.string.backend_disabled, Backend.DISABLED.label())
    }

    @Test
    fun blockedByPolicyFailureAndJobMapToPolicyText() {
        assertEquals(
            Problem(R.string.failure_blocked_by_policy, "cloud blocked in private-only mode"),
            Failure(FailureKind.BLOCKED_BY_POLICY, "cloud blocked in private-only mode").problem(),
        )
        assertEquals(
            Problem(R.string.failure_blocked_by_policy, "server blocked in device-only mode"),
            CoreException.Backend(FailureKind.BLOCKED_BY_POLICY, "server blocked in device-only mode").problem(),
        )
        assertEquals(
            Problem(R.string.failure_blocked_by_policy, "cloud blocked in device-only mode"),
            job("j-policy", "blocked by egress policy: cloud blocked in device-only mode", held = true).problem(),
        )
    }

    @Test
    fun speakerNamesMarkersAndCopyPresetHelpersMatchContract() {
        val conv = Conversation(
            id = "c1",
            createdAt = 1_700_000_000_000L,
            title = "Weekly Sync",
            summary = "Summary",
            segments = listOf(
                Segment("hi", 0, 0.0, 2.0, false, 1_700_000_000_000L, 1_700_000_002_000L, null, false),
                Segment("hello", 2, 2.0, 4.0, false, 1_700_000_002_000L, 1_700_000_004_000L, null, false),
            ),
            source = null,
            sttBackend = null,
            llmBackend = null,
            topics = emptyList(),
            fragment = false,
            speakerNames = mapOf(0L to "  Alice  ", 1L to "   ", 5L to "Bob"),
        )
        val fallback: (Int) -> String = { "Speaker $it" }
        assertEquals("Alice", resolveSpeakerName(0L, conv.speakerNames, fallback))
        assertEquals("Speaker 2", resolveSpeakerName(1L, conv.speakerNames, fallback))
        assertEquals("Speaker 3", resolveSpeakerName(2L, conv.speakerNames, fallback))
        assertEquals(listOf(0L, 1L, 2L, 5L), conversationSpeakerIds(conv))

        assertEquals("[Decision]", markerDisplayText("Decision", "   "))
        assertEquals("[Action] Send notes", markerDisplayText("Action", "  Send notes "))
        assertEquals(4, MarkerKind.entries.map { it.label() }.toSet().size)
        assertEquals(4, MarkerKind.entries.map { it.icon() }.toSet().size)

        val markers = listOf(
            Marker(10L, "c1", 1_700_000_000_000L, MarkerKind.BOOKMARK, "same time as seg 0", 0L),
            Marker(11L, "c1", 1_700_000_001_000L, MarkerKind.DECISION, "mid", 0L),
        )
        val timeline = mergeConversationTimeline(conv.createdAt, conv.segments, markers)
        assertEquals(4, timeline.size)
        assertEquals(true, timeline[0] is ConversationTimelineItem.SegmentItem)
        assertEquals(10L, (timeline[1] as ConversationTimelineItem.MarkerItem).marker.id)
        assertEquals(11L, (timeline[2] as ConversationTimelineItem.MarkerItem).marker.id)
        assertEquals(1, (timeline[3] as ConversationTimelineItem.SegmentItem).index)

        assertEquals(2, CopyPreset.entries.map { it.label() }.toSet().size)
        assertEquals(2, CopyPreset.entries.map { it.hint() }.toSet().size)
        assertEquals(true, defaultCopyOptions("ko").korean)
        assertEquals(false, defaultCopyOptions("en").korean)
        assertEquals(true, defaultCopyOptions("en").mergeConsecutiveSpeaker)
        assertEquals(false, defaultCopyOptions("en", useCorrectedText = false).useCorrectedText)
    }

    @Test
    fun calendarRangeGridBucketsAndDayTimelineHandleBoundaries() {
        val zone = ZoneId.of("Asia/Seoul")
        val day = LocalDate.of(2026, 12, 31)
        val (dayStart, dayEnd) = dayRangeMs(day, zone)
        assertEquals(86_400_000L, dayEnd - dayStart)
        assertEquals(540, tzOffsetMinutesFor(day, zone))

        val month = YearMonth.of(2026, 12)
        val (monthStart, monthEnd) = monthRangeMs(month, zone)
        assertEquals(31L * 86_400_000L, monthEnd - monthStart)

        assertEquals(LocalDate.of(2026, 12, 27), weekStartOf(day, DayOfWeek.SUNDAY))
        assertEquals(LocalDate.of(2026, 12, 28), weekStartOf(day, DayOfWeek.MONDAY))
        assertEquals(7, weekDaysOf(day, DayOfWeek.MONDAY).size)

        val grid = monthGridDays(month, DayOfWeek.SUNDAY)
        assertEquals(42, grid.size)
        assertEquals(LocalDate.of(2026, 11, 29), grid.first())
        assertEquals(31, grid.count { YearMonth.from(it) == month })
        assertEquals(LocalDate.of(2026, 12, 1), grid[2])
        assertEquals(LocalDate.of(2027, 1, 1), grid[33])
        assertEquals("1/1", calendarDayLabel(grid[33], inMonth = false))
        assertEquals("30", calendarDayLabel(grid[1], inMonth = false))
        assertEquals("1", calendarDayLabel(grid[2], inMonth = true))
        assertEquals(LocalDate.of(2027, 1, 9), grid.last())

        val feb2026 = monthGridDays(YearMonth.of(2026, 2), DayOfWeek.SUNDAY)
        assertEquals(42, feb2026.size)
        assertEquals(LocalDate.of(2026, 2, 1), feb2026.first())
        assertEquals(LocalDate.of(2026, 3, 14), feb2026.last())

        val buckets = dayBucketsByDate(
            listOf(
                DayBucket("2026-12-31", 3u, 90_000L),
                DayBucket("not-a-date", 1u, 10_000L),
            ),
        )
        assertEquals(1, buckets.size)
        assertEquals(3uL, buckets[day]?.count)

        val allDayStart = LocalDate.of(2026, 12, 31).atStartOfDay(ZoneOffset.UTC).toInstant().toEpochMilli()
        val allDayEnd = LocalDate.of(2027, 1, 1).atStartOfDay(ZoneOffset.UTC).toInstant().toEpochMilli()
        val allDayEvent = LocalCalendarEvent("e1", "cal1", "Holiday", allDayStart, allDayEnd, allDay = true)
        val morningEvent = LocalCalendarEvent("e2", "cal1", "Standup", dayStart + 3600_000L, dayStart + 5400_000L, allDay = false)
        val nextDayEvent = LocalCalendarEvent("e3", "cal1", "Tomorrow", dayEnd + 3600_000L, dayEnd + 7200_000L, allDay = false)
        assertEquals(true, localCalendarEventOverlapsDay(allDayEvent, day, zone))
        assertEquals(false, localCalendarEventOverlapsDay(allDayEvent, day.plusDays(1), zone))
        assertEquals(false, localCalendarEventOverlapsDay(nextDayEvent, day, zone))

        val conv = ConversationSummary("cv1", dayStart + 1800_000L, "Talk", "", 60_000L, null, false, "")
        val overnight = ConversationSummary("cv_ov", dayEnd - 600_000L, "Overnight", "", 1_200_000L, null, false, "")
        val stats = dayStatsFromConversations(listOf(day, day.plusDays(1)), listOf(conv, overnight), zone)
        assertEquals(2 to 1_260_000L, stats[day])
        assertEquals(1 to 1_200_000L, stats[day.plusDays(1)])
        assertEquals("12/31 23:50–1/1 00:10", formatAgendaTimeSpan(overnight.createdAt, overnight.createdAt + overnight.durationMs, zone))
        assertEquals("00:30–00:31", formatAgendaTimeSpan(conv.createdAt, conv.createdAt + conv.durationMs, zone))

        val merged = mergeDayTimeline(listOf(conv), listOf(morningEvent, nextDayEvent, allDayEvent), day, zone)
        assertEquals(3, merged.size)
        assertEquals("e1", (merged[0] as DayTimelineEntry.CalendarEntry).event.id)
        assertEquals("cv1", (merged[1] as DayTimelineEntry.ConversationEntry).conversation.id)
        assertEquals("e2", (merged[2] as DayTimelineEntry.CalendarEntry).event.id)

        assertEquals(listOf("READ_CALENDAR"), Need.CALENDAR.permissions(33).map { it.substringAfterLast('.') })
    }

    @Test
    fun modelFilterGemmaVisibilityAndSummaryFollowCatalogAndRecommendation() {
        assertEquals(ModelFilter.ALL, ModelFilter.fromRouteArg(null))
        assertEquals(ModelFilter.ALL, ModelFilter.fromRouteArg(""))
        assertEquals(ModelFilter.ALL, ModelFilter.fromRouteArg("unknown"))
        assertEquals(ModelFilter.STT, ModelFilter.fromRouteArg("stt"))
        assertEquals(ModelFilter.LLM, ModelFilter.fromRouteArg("LLM"))
        assertEquals(ModelFilter.DIARIZATION, ModelFilter.fromRouteArg("diarization"))
        assertEquals(ModelFilter.DIARIZATION, ModelFilter.fromRouteArg("DIARIZATION"))
        assertEquals("models", Routes.models(ModelFilter.ALL))
        assertEquals("models/stt", Routes.models(ModelFilter.STT))
        assertEquals("models/llm", Routes.models(ModelFilter.LLM))
        assertEquals("models/diarization", Routes.models(ModelFilter.DIARIZATION))

        val catalogModels = CATALOG.map { it.info }
        val sttOnly = filterPlatformModels(catalogModels, ModelFilter.STT)
        val llmOnly = filterPlatformModels(catalogModels, ModelFilter.LLM)
        val diarOnly = filterPlatformModels(DIARIZATION_CATALOG.map { it.info }, ModelFilter.DIARIZATION)
        val allFiltered = filterPlatformModels(catalogModels, ModelFilter.ALL)
        assertEquals(
            listOf(
                COHERE_NANO_MODEL_ID,
                SENSE_VOICE_MODEL_ID,
                QWEN3_ASR_06B_MODEL_ID,
                WHISPER_SMALL_MODEL_ID,
                WHISPER_TURBO_MODEL_ID,
                NEMOTRON_160MS_MODEL_ID,
                NEMOTRON_320MS_MODEL_ID,
                NEMOTRON_1120MS_MODEL_ID,
                NEMOTRON_MODEL_ID,
            ),
            sttOnly.map { it.id },
        )
        // Nemotron 4종 변종은 UI 카드 목록에서 활성 latency 1장으로 묶인다.
        assertEquals(
            listOf(
                COHERE_NANO_MODEL_ID,
                SENSE_VOICE_MODEL_ID,
                QWEN3_ASR_06B_MODEL_ID,
                WHISPER_SMALL_MODEL_ID,
                WHISPER_TURBO_MODEL_ID,
                NEMOTRON_160MS_MODEL_ID,
            ),
            sttCardsForDisplay(sttOnly, TINYASR_MODEL_ID, 160).map { it.id },
        )
        assertEquals(
            NEMOTRON_1120MS_MODEL_ID,
            sttCardsForDisplay(sttOnly, NEMOTRON_1120MS_MODEL_ID, 160).last().id,
        )
        // LLAMA_CATALOG(GGUF 4종)가 CATALOG·DOWNLOAD_CATALOG·LLM 필터에 모두 포함된다.
        assertEquals(
            listOf(
                "gemma-4-e2b",
                "gemma-4-e4b",
                GEMMA_4_E2B_GGUF_MODEL_ID,
                QWEN_3_5_2B_GGUF_MODEL_ID,
                QWEN_3_5_4B_GGUF_MODEL_ID,
                HY_MT3_1_8B_GGUF_MODEL_ID,
            ),
            llmOnly.map { it.id },
        )
        assertEquals(true, LLAMA_CATALOG.all { llama -> CATALOG.any { it.id == llama.id } })
        assertEquals(true, LLAMA_CATALOG.all { llama -> DOWNLOAD_CATALOG.any { it.id == llama.id } })
        assertEquals(
            listOf(DIARIZATION_PYANNOTE_ID, DIARIZATION_CAMPPLUS_ID, DIARIZATION_TITANET_ID),
            diarOnly.map { it.id },
        )
        assertEquals("gemma-4-e2b", allFiltered.first().id)
        assertEquals("gemma-4-e2b", featuredLlmModel(catalogModels)?.id)
        assertEquals("gemma-4-e2b", effectiveOnDeviceLlmId(catalogModels, ""))
        assertEquals("gemma-4-e4b", effectiveOnDeviceLlmId(catalogModels, "gemma-4-e4b"))
        assertEquals(QWEN_3_5_2B_GGUF_MODEL_ID, effectiveOnDeviceLlmId(catalogModels, QWEN_3_5_2B_GGUF_MODEL_ID))
        assertEquals(true, llmOnly.first { it.id == GEMMA_4_E2B_GGUF_MODEL_ID }.highMemoryWarning)
        assertEquals(true, llmOnly.first { it.id == QWEN_3_5_4B_GGUF_MODEL_ID }.highMemoryWarning)
        assertEquals(false, llmOnly.first { it.id == QWEN_3_5_2B_GGUF_MODEL_ID }.highMemoryWarning)

        // 공용 화자 구분 준비 판정(pyannote + 선택 임베딩)
        assertEquals(false, isDiarizationReady("campplus", mapOf(DIARIZATION_PYANNOTE_ID to ModelState.Ready)))
        assertEquals(
            true,
            isDiarizationReady(
                "campplus",
                mapOf(DIARIZATION_PYANNOTE_ID to ModelState.Ready, DIARIZATION_CAMPPLUS_ID to ModelState.Ready),
            ),
        )
        assertEquals(
            false,
            isDiarizationReady(
                "titanet",
                mapOf(DIARIZATION_PYANNOTE_ID to ModelState.Ready, DIARIZATION_CAMPPLUS_ID to ModelState.Ready),
            ),
        )
        assertEquals(
            true,
            isDiarizationReady(
                "TITANET",
                mapOf(DIARIZATION_PYANNOTE_ID to ModelState.Ready, DIARIZATION_TITANET_ID to ModelState.Ready),
            ),
        )

        // 카탈로그의 GPU/CPU 메모리 정보가 ModelInfo에 그대로 노출된다.
        val e2b = llmOnly.first { it.id == "gemma-4-e2b" }
        val e4b = llmOnly.first { it.id == "gemma-4-e4b" }
        assertEquals(true, e2b.recommended)
        assertEquals(false, e4b.recommended)
        assertEquals(676_000_000L, e2b.memoryBytes)
        assertEquals(1_733_000_000L, e2b.cpuMemoryBytes)
        assertEquals(710_000_000L, e4b.memoryBytes)
        assertEquals(3_283_000_000L, e4b.cpuMemoryBytes)

        // 기본 권장 STT는 TinyASR(OQ-8), 권장 LLM은 Gemma 4 E2B로 요약된다.
        val emptySummary = buildModelOverviewSummary(
            models = catalogModels,
            states = emptyMap(),
            hasTinyAsr = true,
            speechLanguage = "",
            selectedSttId = NEMOTRON_MODEL_ID,
            selectedLlmId = "",
        )
        assertEquals("Nemotron 3.5 ASR Streaming 0.6B", emptySummary.sttName)
        assertEquals(false, emptySummary.sttReady)
        assertEquals("Gemma 4 E2B", emptySummary.llmName)
        assertEquals(false, emptySummary.llmReady)
        assertEquals(true, emptySummary.llmRecommended)

        val tinyReadySummary = buildModelOverviewSummary(
            models = catalogModels,
            states = mapOf(
                TINYASR_KO_ID to ModelState.Ready,
                TINYASR_VAD_ID to ModelState.Ready,
                "gemma-4-e4b" to ModelState.Ready,
            ),
            hasTinyAsr = true,
            speechLanguage = "ko",
            selectedSttId = TINYASR_MODEL_ID,
            selectedLlmId = "",
        )
        assertEquals("TinyASR", tinyReadySummary.sttName)
        assertEquals(true, tinyReadySummary.sttReady)
        assertEquals(1, tinyReadySummary.sttPackCount)
        assertEquals("Gemma 4 E4B", tinyReadySummary.llmName)
        assertEquals(true, tinyReadySummary.llmReady)
        assertEquals(false, tinyReadySummary.llmRecommended)

        val cohereSummary = buildModelOverviewSummary(
            models = catalogModels,
            states = mapOf(COHERE_NANO_MODEL_ID to ModelState.Ready),
            hasTinyAsr = true,
            speechLanguage = "ko",
            selectedSttId = COHERE_NANO_MODEL_ID,
            selectedLlmId = "",
        )
        assertEquals("Cohere Transcribe 2.0 Nano (int8)", cohereSummary.sttName)
        assertEquals(true, cohereSummary.sttReady)
        assertEquals(0, cohereSummary.sttPackCount)

        // TinyASR 기본 4팩은 활성 상태 다음으로 ko → en → ja → zh 순서를 유지한다.
        val tinyPacks = TINYASR_CATALOG.filter { it.id in TINYASR_LANGUAGE_PACK_IDS.values }.map { it.info }
        assertEquals(
            listOf(TINYASR_KO_ID, TINYASR_EN_ID, TINYASR_JA_ID, TINYASR_ZH_ID),
            sortTinyAsrLanguagePacks(tinyPacks.reversed(), emptyMap()).take(4).map { it.id },
        )
        assertEquals(
            listOf(TINYASR_JA_ID, "tinyasr-fr-de", TINYASR_KO_ID, TINYASR_EN_ID, TINYASR_ZH_ID),
            sortTinyAsrLanguagePacks(
                tinyPacks,
                mapOf(TINYASR_JA_ID to ModelState.Ready, "tinyasr-fr-de" to ModelState.Downloading(1, 2)),
            ).take(5).map { it.id },
        )

        // TinyASR 언어팩/보조 파일 기본 펼침은 TinyASR 선택 또는 언어팩 1개 이상 설치 시에만 true.
        assertEquals(true, shouldExpandTinyAsrPacksByDefault(TINYASR_MODEL_ID, 0))
        assertEquals(false, shouldExpandTinyAsrPacksByDefault(COHERE_NANO_MODEL_ID, 0))
        assertEquals(true, shouldExpandTinyAsrPacksByDefault(COHERE_NANO_MODEL_ID, 1))
        assertEquals(false, shouldExpandTinyAsrPacksByDefault(SENSE_VOICE_MODEL_ID, 0))

        // 모델 하위 설정 업데이트가 각 모델군 필드를 독립 유지·클램핑한다.
        var s = settings
        s = updateTinyAsrLanguage(s, "ko")
        s = updateTinyAsrThreads(s, 12u)
        assertEquals("ko", s.speechLanguage)
        assertEquals("ko", s.modelOptions.tinyasr.language)
        assertEquals(8.toUByte(), s.tinyasrThreads)
        assertEquals(8.toUByte(), s.modelOptions.tinyasr.threads)

        s = updateCohereOptions(s, language = " en ", usePunct = false, useItn = false, threads = 4u)
        assertEquals("en", s.modelOptions.cohere.language)
        assertEquals(false, s.modelOptions.cohere.usePunct)
        assertEquals(false, s.modelOptions.cohere.useItn)
        assertEquals(4.toUByte(), s.modelOptions.cohere.threads)

        s = updateSenseVoiceOptions(s, language = "yue", useItn = false, threads = 6u)
        assertEquals("yue", s.modelOptions.senseVoice.language)
        assertEquals(false, s.modelOptions.senseVoice.useItn)
        assertEquals(6.toUByte(), s.modelOptions.senseVoice.threads)

        s = updateWhisperOptions(s, language = "ja", threads = 3u)
        assertEquals("ja", s.modelOptions.whisper.language)
        assertEquals(3.toUByte(), s.modelOptions.whisper.threads)

        s = updateQwenAsrOptions(s, language = "zh", chunkSeconds = 99u, threads = 4u, hotwords = " Weft, Omi ")
        assertEquals("zh", s.modelOptions.qwenAsr.language)
        assertEquals(30.toUByte(), s.modelOptions.qwenAsr.chunkSeconds)
        assertEquals("Weft, Omi", s.modelOptions.qwenAsr.hotwords)

        s = s.copy(onDeviceSttModel = NEMOTRON_MODEL_ID)
        s = updateNemotronOptions(s, latencyMs = 160u, threads = 2u)
        assertEquals(160.toUShort(), s.modelOptions.nemotron.latencyMs)
        assertEquals(NEMOTRON_160MS_MODEL_ID, s.onDeviceSttModel)
        s = updateNemotronOptions(s, latencyMs = 999u)
        assertEquals(560.toUShort(), s.modelOptions.nemotron.latencyMs)
        assertEquals(NEMOTRON_MODEL_ID, s.onDeviceSttModel)

        s = updateLocalLlmOptions(s, threads = 4u, disableThinking = false, useGpu = false, contextSize = 32_768u)
        assertEquals(4.toUByte(), s.modelOptions.llm.threads)
        assertEquals(false, s.modelOptions.llm.disableThinking)
        assertEquals(false, s.modelOptions.llm.useGpu)
        assertEquals(8_192u, s.modelOptions.llm.contextSize)
        assertEquals(4_096u, updateLocalLlmOptions(s, contextSize = 0u).modelOptions.llm.contextSize)

        s = updateDiarizationSettings(
            s,
            enabled = false,
            embeddingModel = " TITANET ",
            threshold = Float.NaN,
            maxSpeakers = 99u,
            threads = 12u,
        )
        assertEquals(false, s.diarizationEnabled)
        assertEquals("titanet", s.diarizationEmbeddingModel)
        assertEquals(0.5f, s.diarizationThreshold)
        assertEquals(20.toUByte(), s.diarizationMaxSpeakers)
        assertEquals(8.toUByte(), s.diarizationThreads)
        // 타 모델 옵션 변경이 다른 모델군 옵션을 덮어쓰지 않는다.
        assertEquals("Weft, Omi", s.modelOptions.qwenAsr.hotwords)
        assertEquals("en", s.modelOptions.cohere.language)
    }

    @Test
    fun timeFormatsCoverSameDayMidnightLongDurationAndTimezones() {
        val utc = ZoneOffset.UTC
        val ny = ZoneId.of("America/New_York")

        // 같은 날 범위 · 길이 0 · 음수 길이
        val startUtc = LocalDateTime.of(2026, 12, 31, 14, 5, 12).toInstant(utc).toEpochMilli()
        assertEquals("2026-12-31 14:05:12", TimeFormats.formatStartDateTime(startUtc, utc))
        assertEquals("2026-12-31 14:05 · 13:28", TimeFormats.formatHistoryItemMeta(startUtc, 808_000L, utc))
        assertEquals("2026-12-31 14:05 · 00:00", TimeFormats.formatHistoryItemMeta(startUtc, -5_000L, utc))
        assertEquals("2026-12-31 14:05:12 – 14:18:40", TimeFormats.formatConversationHeaderRange(startUtc, 808_000L, utc))
        assertEquals("2026-12-31 14:05:12", TimeFormats.formatConversationHeaderRange(startUtc, 0L, utc))
        assertEquals("14:05:45 (+00:33)", TimeFormats.formatSegmentTimestamp(startUtc + 33_000L, startUtc, utc))
        assertEquals("14:05:07 (+00:00)", TimeFormats.formatSegmentTimestamp(startUtc - 5_000L, startUtc, utc))

        // 자정 넘김: 종료 시각에 전체 날짜 포함
        val nightUtc = LocalDateTime.of(2026, 12, 31, 23, 55, 10).toInstant(utc).toEpochMilli()
        assertEquals(
            "2026-12-31 23:55:10 – 2027-01-01 00:12:05",
            TimeFormats.formatConversationHeaderRange(nightUtc, 1_015_000L, utc),
        )

        // 1시간 이상: H:MM:SS 및 +H:MM:SS
        val longMs = 3_909_000L // 1h 5m 9s
        assertEquals("1:05:09", TimeFormats.formatDurationCompact(longMs))
        assertEquals("2026-12-31 14:05 · 1:05:09", TimeFormats.formatHistoryItemMeta(startUtc, longMs, utc))
        assertEquals("15:10:21 (+1:05:09)", TimeFormats.formatSegmentTimestamp(startUtc + longMs, startUtc, utc))

        // 비-KST 타임존(America/New_York EST -05:00) 및 자정 넘김 차이
        assertEquals("2026-12-31 09:05:12", TimeFormats.formatStartDateTime(startUtc, ny))
        assertEquals("2026-12-31 09:05 · 13:28", TimeFormats.formatHistoryItemMeta(startUtc, 808_000L, ny))
        assertEquals(
            "2026-12-31 18:55:10 – 19:12:05",
            TimeFormats.formatConversationHeaderRange(nightUtc, 1_015_000L, ny),
        )
        assertEquals("19:00:10 (+05:00)", TimeFormats.formatSegmentTimestamp(nightUtc + 300_000L, nightUtc, ny))

        // 실시간 시작 시각 추정 및 전체 복사 포맷
        val seg1 = Segment("Hello", 0, 4.0, 6.0, false, startUtc + 4_000L, startUtc + 6_000L, null, false)
        val segBlank = Segment("   ", 0, 6.0, 7.0, false, startUtc + 6_000L, startUtc + 7_000L, null, false)
        val seg2 = Segment("World", 1, 70.0, 72.0, false, null, null, null, false)
        assertEquals(startUtc, TimeFormats.resolveLiveStartMs(startUtc + 10_000L, listOf(seg1)))
        assertEquals(startUtc - 2_000L, TimeFormats.resolveLiveStartMs(startUtc - 2_000L, listOf(seg1)))
        val copied = TimeFormats.formatLiveTranscriptForCopy(
            startedAtMs = startUtc,
            segments = listOf(seg1, segBlank, seg2),
            speakerLabel = { "Speaker ${it + 1}" },
            zone = utc,
        )
        assertEquals(
            "2026-12-31 14:05:12\n\n[14:05:16 (+00:04)] Speaker 1: Hello\n[14:06:22 (+01:10)] Speaker 2: World",
            copied,
        )
    }

    @Test
    fun settingsGroupsMatchFourGroupsAndPreserveEveryEntryWithoutDuplicates() {
        assertEquals(
            listOf(
                SettingsGroup.PROCESSING_AI,
                SettingsGroup.AUDIO_DEVICE,
                SettingsGroup.EDITING_AUTOMATION,
                SettingsGroup.DATA_APP,
            ),
            SETTINGS_GROUP_ENTRIES.keys.toList(),
        )
        val allGrouped = SETTINGS_GROUP_ENTRIES.values.flatten() + DEVELOPER_SETTINGS_ENTRIES
        assertEquals(allGrouped.size, allGrouped.toSet().size)
        assertEquals(SettingsEntryKey.entries.toSet(), allGrouped.toSet())
        assertEquals(listOf(SettingsEntryKey.DEVELOPER_BLE_CAPTURE), DEVELOPER_SETTINGS_ENTRIES)

        assertEquals(
            listOf(
                SettingsEntryKey.PROCESSING,
                SettingsEntryKey.MODELS,
                SettingsEntryKey.CLOUD_MODELS,
                SettingsEntryKey.SERVERS,
                SettingsEntryKey.QUEUE,
                SettingsEntryKey.SPEAKERS,
            ),
            SETTINGS_GROUP_ENTRIES[SettingsGroup.PROCESSING_AI],
        )
        assertEquals(
            listOf(
                SettingsEntryKey.OMI_DEVICE,
                SettingsEntryKey.OMI_BUTTON,
                SettingsEntryKey.AUDIO_TEST,
                SettingsEntryKey.BATTERY,
                SettingsEntryKey.WIDGET_SOURCE,
                SettingsEntryKey.CALENDAR_SETTINGS,
            ),
            SETTINGS_GROUP_ENTRIES[SettingsGroup.AUDIO_DEVICE],
        )
        assertEquals("cloud-models", Routes.CLOUD_MODELS)
        assertEquals("servers", Routes.SERVERS)
        assertEquals("speakers", Routes.SPEAKERS)
        assertEquals("calendar-settings", Routes.CALENDAR_SETTINGS)
        assertEquals("permissions", Routes.PERMISSIONS)
        assertEquals(true, Routes.SPEAKERS in SETTINGS_DETAIL_ROUTES)
        assertEquals(true, Routes.CALENDAR_SETTINGS in SETTINGS_DETAIL_ROUTES)
        assertEquals(true, Routes.PERMISSIONS in SETTINGS_DETAIL_ROUTES)
        assertEquals(true, SettingsEntryKey.PERMISSIONS in SETTINGS_GROUP_ENTRIES[SettingsGroup.DATA_APP].orEmpty())

        val aboutText = formatAboutDetails("Weft", listOf("Version" to "0.1.0 (1)", "Build" to "abc12345"))
        assertEquals("Weft\nVersion: 0.1.0 (1)\nBuild: abc12345", aboutText)
    }

    @Test
    fun cloudProviderSwitchPreservesModelsAndCustomConfigIsConditional() {
        // STT 제공자별 모델 보존 및 하위 호환 단일 필드 마이그레이션
        val sttLegacy = settings.copy(cloudStt = CloudStt.GEMINI, cloudSttModel = "gemini-2.5-flash")
        val sttSwitched = sttLegacy.withCloudSttProvider(CloudStt.DEEPGRAM)
        assertEquals(CloudStt.DEEPGRAM, sttSwitched.cloudStt)
        assertEquals("gemini-2.5-flash", sttSwitched.cloudSttModelFor(CloudStt.GEMINI))
        assertEquals("", sttSwitched.cloudSttModelFor(CloudStt.DEEPGRAM))
        val sttBoth = sttSwitched.withCloudSttModel(CloudStt.DEEPGRAM, "nova-3")
        val sttBack = sttBoth.withCloudSttProvider(CloudStt.GEMINI)
        assertEquals("gemini-2.5-flash", sttBack.cloudSttModel)
        assertEquals("nova-3", sttBack.cloudSttModelFor(CloudStt.DEEPGRAM))

        // LLM 제공자별 모델 보존(OpenAI · Gemini · Anthropic · Custom)
        val llm1 = settings.copy(cloudLlm = CloudLlm.OPEN_AI, cloudLlmModel = "gpt-5-mini")
        val llm2 = llm1.withCloudLlmProvider(CloudLlm.GEMINI).withCloudLlmModel(CloudLlm.GEMINI, "gemini-2.5-pro")
        val llm3 = llm2.withCloudLlmProvider(CloudLlm.ANTHROPIC).withCloudLlmModel(CloudLlm.ANTHROPIC, "claude-sonnet-4")
        val llm4 = llm3.withCloudLlmProvider(CloudLlm.CUSTOM).withCloudLlmModel(CloudLlm.CUSTOM, "glm-5")
        assertEquals("gpt-5-mini", llm4.cloudLlmModelFor(CloudLlm.OPEN_AI))
        assertEquals("gemini-2.5-pro", llm4.cloudLlmModelFor(CloudLlm.GEMINI))
        assertEquals("claude-sonnet-4", llm4.cloudLlmModelFor(CloudLlm.ANTHROPIC))
        assertEquals("glm-5", llm4.cloudLlmModelFor(CloudLlm.CUSTOM))
        assertEquals("glm-5", llm4.customLlmModel)

        val llmBackOpenAi = llm4.withCloudLlmProvider(CloudLlm.OPEN_AI)
        assertEquals("gpt-5-mini", llmBackOpenAi.cloudLlmModel)
        assertEquals("glm-5", llmBackOpenAi.customLlmModel)

        // Custom LLM 완료 판별은 맵 기반 모델명도 인식한다.
        val mapOnlyCustom = settings.copy(
            llm = Backend.CLOUD,
            cloudLlm = CloudLlm.CUSTOM,
            customLlmUrl = "https://opencode.ai/inference/go/openai/v1",
            customLlmModel = "",
            cloudLlmModels = mapOf("custom" to "kimi-k2"),
        )
        assertEquals(true, cloudLlmComplete(mapOnlyCustom, emptySet()))
        assertEquals(emptyList<Gap>(), gaps(mapOnlyCustom, emptySet()) { true })

        // Custom 조건부 노출
        assertEquals(false, shouldShowCustomLlmConfig(CloudLlm.OPEN_AI))
        assertEquals(false, shouldShowCustomLlmConfig(CloudLlm.GEMINI))
        assertEquals(false, shouldShowCustomLlmConfig(CloudLlm.ANTHROPIC))
        assertEquals(true, shouldShowCustomLlmConfig(CloudLlm.CUSTOM))

        // 전 제공자 /models 조회 가능 여부
        assertEquals(false, canLoadCloudLlmModels(settings, emptySet(), CloudLlm.OPEN_AI))
        assertEquals(true, canLoadCloudLlmModels(settings, setOf(SecretKey.OPEN_AI), CloudLlm.OPEN_AI))
        assertEquals(true, canLoadCloudLlmModels(settings, setOf(SecretKey.GEMINI), CloudLlm.GEMINI))
        assertEquals(true, canLoadCloudLlmModels(settings, setOf(SecretKey.ANTHROPIC), CloudLlm.ANTHROPIC))
        assertEquals(false, canLoadCloudLlmModels(settings, emptySet(), CloudLlm.CUSTOM))
        assertEquals(true, canLoadCloudLlmModels(mapOnlyCustom, emptySet(), CloudLlm.CUSTOM))
    }

    @Test
    fun opencodeGoPresetHeadersValidationAndGapShortcutsWork() {
        val preset = opencodeGoPreset()
        assertEquals("https://opencode.ai/inference/go/openai/v1", preset.baseUrl)
        assertEquals("x-opencode-session", preset.headerName)
        assertEquals(true, headerUsesSessionTemplate(preset.headerValue))

        // 프리셋 적용은 기존 다른 헤더를 보존하고 동일 이름 헤더(대소문자 무시)는 교체한다.
        val initial = settings.copy(
            customLlmHeaders = listOf(
                CustomHeader("X-Trace-Source", "weft"),
                CustomHeader("X-OpenCode-Session", "old-{{session_id}}"),
            ),
        )
        val applied = initial.applyOpenCodeGoPreset(preset)
        assertEquals(preset.baseUrl, applied.customLlmUrl)
        assertEquals(
            listOf(
                CustomHeader("X-Trace-Source", "weft"),
                CustomHeader(preset.headerName, preset.headerValue),
            ),
            applied.customLlmHeaders,
        )

        // 수정·삭제 CRUD
        val edited = updateCustomHeaderAt(applied.customLlmHeaders, 0, CustomHeader(" X-Env ", " prod "))
        assertEquals(CustomHeader("X-Env", "prod"), edited[0])
        val removed = removeCustomHeaderAt(edited, 1)
        assertEquals(listOf(CustomHeader("X-Env", "prod")), removed)

        // 코어 FFI 헤더 검증 재사용
        assertNull(validateCustomHeaderError(preset.headerName, preset.headerValue))
        assertEquals(R.string.cloud_header_error_empty, validateCustomHeaderError("  ", "v"))
        assertEquals(R.string.cloud_header_error_reserved, validateCustomHeaderError("Authorization", "Bearer x"))
        assertEquals(R.string.cloud_header_error_reserved, validateCustomHeaderError("Host", "example.com"))
        assertEquals(R.string.cloud_header_error_reserved, validateCustomHeaderError("Content-Length", "10"))
        assertEquals(R.string.cloud_header_error_reserved, validateCustomHeaderError("Transfer-Encoding", "chunked"))
        assertEquals(R.string.cloud_header_error_value, validateCustomHeaderError("X-Custom", "line1\r\nline2"))
        assertEquals(R.string.cloud_header_error_name, validateCustomHeaderError("Bad Header", "ok"))

        // Gap 직행 라우팅과 우선순위(전사 차단 우선 · 중복 제거)
        assertEquals(Routes.models(ModelFilter.STT), Gap.STT_MODEL.targetRoute())
        assertEquals(Routes.models(ModelFilter.LLM), Gap.LLM_MODEL.targetRoute())
        assertEquals(Routes.CLOUD_MODELS, Gap.STT_KEY.targetRoute())
        assertEquals(Routes.CLOUD_MODELS, Gap.LLM_KEY.targetRoute())
        assertEquals(Routes.CLOUD_MODELS, Gap.LLM_ADDRESS.targetRoute())
        assertEquals(Routes.SERVERS, Gap.SERVER_ADDRESS.targetRoute())
        assertEquals(Routes.SERVERS, Gap.SERVER_TOKEN.targetRoute())
        assertEquals(Routes.SERVERS, Gap.LLM_SERVER.targetRoute())
        assertEquals(Routes.PROCESSING, Gap.STT_BLOCKED_BY_POLICY.targetRoute())
        assertEquals(
            listOf(
                Routes.CLOUD_MODELS to R.string.gap_open_cloud_models,
                Routes.SERVERS to R.string.gap_open_servers,
            ),
            gapShortcuts(listOf(Gap.LLM_SERVER, Gap.STT_KEY, Gap.LLM_KEY)),
        )
    }

    @Test
    fun featuredLlmShortNameStripsPrefixAndAvoidsDownloadCollision() {
        val e2b = CATALOG.first { it.id == "gemma-4-e2b" }.info
        val e4b = CATALOG.first { it.id == "gemma-4-e4b" }.info
        assertEquals("E2B", featuredLlmShortName(e2b))
        assertEquals("E4B", featuredLlmShortName(e4b))
        assertEquals("Demo Summary 2B", featuredLlmShortName(ModelInfo("demo-llm", ModelKind.LLM, "Demo Summary 2B", 1, true)))
    }

    @Test
    fun untitledOrDisabledLlmPromptsTitleAndListFallsBackToPreview() {
        val blankTitle = Conversation(
            id = "c1",
            createdAt = 1_700_000_000_000L,
            title = "  ",
            summary = "",
            segments = emptyList(),
            source = null,
            sttBackend = null,
            llmBackend = null,
            topics = emptyList(),
            fragment = false,
            speakerNames = emptyMap(),
        )
        val titled = blankTitle.copy(title = "Weekly Sync")

        assertEquals(true, shouldShowTitlePromptCta(blankTitle, Backend.ON_DEVICE))
        assertEquals(true, shouldShowTitlePromptCta(blankTitle, Backend.DISABLED))
        assertEquals(true, shouldShowTitlePromptCta(titled, Backend.DISABLED))
        assertEquals(false, shouldShowTitlePromptCta(titled, Backend.CLOUD))

        val withSummary = ConversationSummary("s1", 10L, "", "Saved summary", 1_000L, null, false, "First spoken line")
        val previewOnly = withSummary.copy(id = "s2", summary = "   ")
        val emptyBoth = withSummary.copy(id = "s3", summary = "", preview = "  ")
        assertEquals("Saved summary", conversationListSecondaryText(withSummary))
        assertEquals("First spoken line", conversationListSecondaryText(previewOnly))
        assertNull(conversationListSecondaryText(emptyBoth))
    }

    @Test
    fun splitBoundarySpeakersDirectoryAndCalendarToggleHelpersWork() {
        val segs = listOf(
            Segment("First", 0, 0.0, 2.0, false, 1_000L, 3_000L, null, false),
            Segment("Second", 1, 5.0, 8.0, false, 6_000L, 9_000L, null, false),
            Segment("Third", 0, 12.0, 15.0, false, null, null, null, false),
        )
        val conv = Conversation("c1", 1_000L, "T", "S", segs, null, null, null, emptyList(), false, emptyMap())
        assertEquals(listOf(1, 2), conversationSplitIndices(conv))
        assertEquals(6_000L, computeConversationSplitAtMs(conv))
        assertEquals(13_000L, computeConversationSplitAtMs(conv, 2))
        assertNull(computeConversationSplitAtMs(conv, 0))
        assertNull(computeConversationSplitAtMs(conv, 3))
        assertEquals(emptyList<Int>(), conversationSplitIndices(conv.copy(segments = segs.take(1))))
        assertNull(computeConversationSplitAtMs(conv.copy(segments = segs.take(1))))

        // 화자 이름 사전 검증 및 정렬
        assertEquals("spk-12345678", newSpeakerProfileId("1234-5678-90ab-cdef"))
        assertNull(validateSpeakerProfileName("   "))
        assertEquals("Alice", validateSpeakerProfileName("  Alice  "))
        assertNull(validateSpeakerProfileName("a".repeat(MAX_SPEAKER_NAME_LENGTH + 1)))
        val sorted = sortedSpeakerProfiles(
            listOf(
                uniffi.weft.SpeakerProfile("spk-2", "charlie", emptyList(), 0u, 2L),
                uniffi.weft.SpeakerProfile("spk-1", "Alice", emptyList(), 0u, 1L),
                uniffi.weft.SpeakerProfile("spk-3", "bob", emptyList(), 0u, 3L),
            ),
        )
        assertEquals(listOf("Alice", "bob", "charlie"), sorted.map { it.name })

        // 로컬 캘린더 ID 토글
        assertEquals(setOf("1"), toggleCalendarId(emptySet(), "1", true))
        assertEquals(setOf("1", "2"), toggleCalendarId(setOf("1"), "2", true))
        assertEquals(setOf("2"), toggleCalendarId(setOf("1", "2"), "1", false))
    }

    @Test
    fun customHeaderSecretPreservationAndDirectCloudTestRulesWork() {
        val preset = opencodeGoPreset()
        assertEquals(true, isPublicCustomHeaderValue(preset.headerValue, preset.headerValue))
        assertEquals(false, isPublicCustomHeaderValue("secret-token-value", preset.headerValue))
        assertEquals(false, isPublicCustomHeaderValue("custom-{{session_id}}", preset.headerValue))

        val secretHeader = CustomHeader("X-Api-Token", "saved-secret")
        assertEquals("saved-secret", resolveCustomHeaderSaveValue(secretHeader, ""))
        assertEquals("saved-secret", resolveCustomHeaderSaveValue(secretHeader, "   "))
        assertEquals("new-secret", resolveCustomHeaderSaveValue(secretHeader, "  new-secret  "))
        assertEquals("", resolveCustomHeaderSaveValue(null, "   "))
        assertEquals("fresh", resolveCustomHeaderSaveValue(null, " fresh "))

        // 공개 템플릿도 편집 시 빈 입력이면 기존 값을 보존한다.
        val publicHeader = CustomHeader(preset.headerName, preset.headerValue)
        assertEquals(preset.headerValue, resolveCustomHeaderSaveValue(publicHeader, ""))

        // 선택 제공자 직접 테스트는 1순위 LLM(DISABLED/ON_DEVICE)과 무관하고 전송 정책만 따른다.
        val disabledPrimary = settings.copy(llm = Backend.DISABLED, cloudLlm = CloudLlm.OPEN_AI)
        assertEquals(false, canTestCloudLlm(disabledPrimary, emptySet()))
        assertEquals(true, canTestCloudLlm(disabledPrimary, setOf(SecretKey.OPEN_AI)))
        assertEquals(
            false,
            canTestCloudLlm(disabledPrimary.copy(egressPolicy = EgressPolicy.PRIVATE_ONLY), setOf(SecretKey.OPEN_AI)),
        )
        assertEquals(
            false,
            canTestCloudLlm(disabledPrimary.copy(egressPolicy = EgressPolicy.DEVICE_ONLY), setOf(SecretKey.OPEN_AI)),
        )
    }

    @Test
    fun launchRequestActionGuardsResumeKeyguardAndDeduplicatesLiveRoute() {
        // ROUTE=LIVE + PHONE_MIC가 함께 오고 RESUMED·잠금 해제 상태면 LIVE 이동을 한 번만 수행한다.
        assertEquals(
            LaunchRequestAction(
                openRoute = Routes.LIVE,
                consumeRoute = true,
                startPhoneMic = true,
                consumeStartSource = true,
            ),
            resolveLaunchRequestAction(
                requestedRoute = Routes.LIVE,
                requestedStartSource = uniffi.weft.Source.PHONE_MIC,
                isResumed = true,
                isKeyguardLocked = false,
                sessionState = uniffi.weft.State.IDLE,
            ),
        )
        // RESUMED 전이거나 잠금화면이면 대기(소비·이동·시작 보류).
        assertEquals(
            LaunchRequestAction(),
            resolveLaunchRequestAction(
                requestedRoute = Routes.LIVE,
                requestedStartSource = uniffi.weft.Source.PHONE_MIC,
                isResumed = false,
                isKeyguardLocked = false,
                sessionState = uniffi.weft.State.IDLE,
            ),
        )
        assertEquals(
            LaunchRequestAction(),
            resolveLaunchRequestAction(
                requestedRoute = Routes.LIVE,
                requestedStartSource = uniffi.weft.Source.PHONE_MIC,
                isResumed = true,
                isKeyguardLocked = true,
                sessionState = uniffi.weft.State.IDLE,
            ),
        )
        // 이미 녹음 중이면 중복 시작하지 않고 요청만 소비한다.
        assertEquals(
            LaunchRequestAction(
                openRoute = Routes.LIVE,
                consumeRoute = true,
                startPhoneMic = false,
                consumeStartSource = true,
            ),
            resolveLaunchRequestAction(
                requestedRoute = Routes.LIVE,
                requestedStartSource = uniffi.weft.Source.PHONE_MIC,
                isResumed = true,
                isKeyguardLocked = false,
                sessionState = uniffi.weft.State.LISTENING,
            ),
        )
        // 일반 화면 이동은 잠금·생명주기와 무관하게 즉시 처리하고, 비지원 시작 소스는 버린다.
        assertEquals(
            LaunchRequestAction(openRoute = Routes.SD_CARD, consumeRoute = true),
            resolveLaunchRequestAction(
                requestedRoute = Routes.SD_CARD,
                requestedStartSource = null,
                isResumed = false,
                isKeyguardLocked = true,
                sessionState = null,
            ),
        )
        assertEquals(
            LaunchRequestAction(openRoute = Routes.LIVE, consumeRoute = true, consumeStartSource = true),
            resolveLaunchRequestAction(
                requestedRoute = Routes.LIVE,
                requestedStartSource = uniffi.weft.Source.OMI,
                isResumed = true,
                isKeyguardLocked = true,
                sessionState = null,
            ),
        )
    }

    @Test
    fun activeServerRanksSkipDisabledAndBlankUrlProfiles() {
        val servers = listOf(
            ServerProfile("s-off", "Off", "https://off.example", enabled = false),
            ServerProfile("s-1", "First", "https://one.example", enabled = true),
            ServerProfile("s-blank", "Blank", "   ", enabled = true),
            ServerProfile("s-2", "Second", "https://two.example", enabled = true),
            ServerProfile("s-3", "Third", "https://three.example", enabled = true),
        )
        assertEquals(
            mapOf("s-1" to 1, "s-2" to 2, "s-3" to 3),
            servers.activeServerRanks(),
        )
    }

    @Test
    fun permissionRowsAndFoldableDetectionFollowSdkAndDeviceRules() {
        // API 30 이하: 알림·정확한 알람 불필요, 블루투스는 위치 권한 안내.
        val api30 = buildPermissionRows(
            PermissionSnapshot(
                sdkInt = 30,
                notificationsGranted = false,
                bluetoothGranted = false,
                microphoneGranted = true,
                calendarGranted = false,
                batteryUnrestricted = false,
                exactAlarmGranted = false,
            ),
        ).associateBy { it.id }
        assertEquals(PermissionStatus.NOT_REQUIRED, api30.getValue(PermissionItemId.NOTIFICATIONS).status)
        assertEquals(PermissionActionKind.NONE, api30.getValue(PermissionItemId.NOTIFICATIONS).action)
        assertEquals(PermissionStatus.NOT_REQUIRED, api30.getValue(PermissionItemId.EXACT_ALARM).status)
        assertEquals(true, api30.getValue(PermissionItemId.BLUETOOTH).usesLegacyLocationBluetooth)
        assertEquals(PermissionActionKind.REQUEST_DIALOG, api30.getValue(PermissionItemId.BLUETOOTH).action)
        assertEquals(PermissionRequirement.RECOMMENDED, api30.getValue(PermissionItemId.BATTERY_OPTIMIZATION).requirement)
        assertEquals(PermissionActionKind.OPEN_SYSTEM_SETTINGS, api30.getValue(PermissionItemId.BATTERY_OPTIMIZATION).action)
        assertEquals(1 to 4, summarizePermissionRows(api30.values.toList()))

        // API 35: 6개 항목 모두 활성, 미허용 런타임은 REQUEST_DIALOG, 시스템 항목은 OPEN_SYSTEM_SETTINGS.
        val api35 = buildPermissionRows(
            PermissionSnapshot(
                sdkInt = 35,
                notificationsGranted = true,
                bluetoothGranted = true,
                microphoneGranted = true,
                calendarGranted = false,
                batteryUnrestricted = true,
                exactAlarmGranted = false,
            ),
        ).associateBy { it.id }
        assertEquals(false, api35.getValue(PermissionItemId.BLUETOOTH).usesLegacyLocationBluetooth)
        assertEquals(PermissionActionKind.NONE, api35.getValue(PermissionItemId.NOTIFICATIONS).action)
        assertEquals(PermissionRequirement.OPTIONAL, api35.getValue(PermissionItemId.CALENDAR).requirement)
        assertEquals(PermissionActionKind.REQUEST_DIALOG, api35.getValue(PermissionItemId.CALENDAR).action)
        assertEquals(PermissionRequirement.OPTIONAL, api35.getValue(PermissionItemId.EXACT_ALARM).requirement)
        assertEquals(PermissionActionKind.OPEN_SYSTEM_SETTINGS, api35.getValue(PermissionItemId.EXACT_ALARM).action)
        assertEquals(4 to 6, summarizePermissionRows(api35.values.toList()))

        // 폴더블 감지: 힌지/센서, 삼성 Fold 모델(접힘 포함), 삼성 정사각형 화면만 표시하고 일반 폰·태블릿은 제외.
        assertEquals(true, isFoldableDevice(true, false, "Google", "Pixel", 412f, 915f))
        assertEquals(true, isFoldableDevice(false, true, "Google", "Pixel Fold", 412f, 915f))
        assertEquals(true, isFoldableDevice(false, false, "Samsung", "SM-F966N", 384f, 832f))
        assertEquals(true, isFoldableDevice(false, false, "samsung", "SM-W9026", 400f, 880f))
        assertEquals(true, isFoldableDevice(false, false, "Samsung", "Unknown", 700f, 760f))
        assertEquals(false, isFoldableDevice(false, false, "Samsung", "SM-S931N", 412f, 915f))
        assertEquals(false, isFoldableDevice(false, false, "Google", "Pixel 9", 412f, 915f))
        assertEquals(false, isFoldableDevice(false, false, "Samsung", "SM-X910", 1280f, 800f))
    }

    @Test
    fun calendarAccountGroupingBulkToggleAndReturnStateWork() {
        val calendars = listOf(
            LocalCalendarInfo("c-local-2", "Personal", "", 0xFF111111.toInt(), ""),
            LocalCalendarInfo("c-work-b", "Team", "work@example.com", 0xFF222222.toInt(), "com.google"),
            LocalCalendarInfo("c-home", "Home", "alpha@example.com", 0xFF333333.toInt(), "com.google"),
            LocalCalendarInfo("c-local-1", "Birthdays", "", 0xFF444444.toInt(), LOCAL_CALENDAR_ACCOUNT_TYPE),
            LocalCalendarInfo("c-work-a", "Focus", "work@example.com", 0xFF555555.toInt(), "com.google"),
            LocalCalendarInfo("c-work-ex", "Meetings", "work@example.com", 0xFF666666.toInt(), "com.exchange"),
            LocalCalendarInfo("c-samsung-local", "My phone", "Phone", 0xFF777777.toInt(), "local"),
        )
        assertEquals(true, calendars[0].isLocalAccount())
        assertEquals(true, calendars[3].isLocalAccount())
        assertEquals(true, calendars[6].isLocalAccount())
        assertEquals(false, calendars[1].isLocalAccount())

        val groups = groupCalendarsByAccount(calendars)
        // 일반 계정(알파벳·타입 순) → 이름 있는 로컬 계정 → 이름 없는 로컬 기기 묶음 순서.
        assertEquals(
            listOf("alpha@example.com", "work@example.com", "work@example.com", "Phone", ""),
            groups.map { it.accountName },
        )
        assertEquals(
            listOf("com.google", "com.exchange", "com.google", "local", LOCAL_CALENDAR_ACCOUNT_TYPE),
            groups.map { it.accountType },
        )
        assertEquals(listOf("c-work-a", "c-work-b"), groups[2].calendars.map { it.id })
        assertEquals(listOf("c-local-1", "c-local-2"), groups[4].calendars.map { it.id })

        // 중복 계정명만 타입을 함께 표시한다.
        val duplicates = setOf("work@example.com")
        assertEquals("alpha@example.com", formatCalendarAccountHeader(groups[0], "On this device", duplicates))
        assertEquals("work@example.com (com.exchange)", formatCalendarAccountHeader(groups[1], "On this device", duplicates))
        assertEquals("On this device", formatCalendarAccountHeader(groups[4], "On this device", duplicates))

        // 계정 일괄 토글: 일부만 선택 → 전체 선택 → 전체 해제 (다른 계정 선택 보존).
        val workGoogle = groups[2]
        assertEquals(1 to 2, calendarGroupSelectionCount(workGoogle, setOf("c-home", "c-work-a")))
        val allSelected = toggleCalendarAccount(setOf("c-home", "c-work-a"), workGoogle)
        assertEquals(setOf("c-home", "c-work-a", "c-work-b"), allSelected)
        val noneSelected = toggleCalendarAccount(allSelected, workGoogle)
        assertEquals(setOf("c-home"), noneSelected)
        val emptySelected = toggleCalendarAccount(setOf("c-home"), workGoogle.copy(calendars = emptyList()))
        assertEquals(setOf("c-home"), emptySelected)

        // 캘린더 → 대화 열기 → 복귀 상태 보존(1패인 vs 2패인).
        val initial = CalendarViewSnapshot(
            viewMode = HistoryViewMode.CALENDAR,
            selectedDateIso = "2026-12-15",
            span = CalendarSpan.WEEK,
            scrollIndex = 4,
            scrollOffset = 128,
            selectedConversationId = null,
        )
        val opened = preserveCalendarOnOpenConversation(initial, "conv-42")
        assertEquals("conv-42", opened.selectedConversationId)
        assertEquals(HistoryViewMode.CALENDAR, opened.viewMode)
        assertEquals("2026-12-15", opened.selectedDateIso)
        assertEquals(CalendarSpan.WEEK, opened.span)
        assertEquals(4, opened.scrollIndex)
        assertEquals(128, opened.scrollOffset)

        val returnedCompact = resolveCalendarReturnState(opened, isTwoPane = false)
        assertEquals(HistoryViewMode.CALENDAR, returnedCompact.viewMode)
        assertEquals("2026-12-15", returnedCompact.selectedDateIso)
        assertEquals(CalendarSpan.WEEK, returnedCompact.span)
        assertEquals(4, returnedCompact.scrollIndex)
        assertEquals(128, returnedCompact.scrollOffset)
        assertNull(returnedCompact.selectedConversationId)

        val returnedTwoPane = resolveCalendarReturnState(opened, isTwoPane = true)
        assertEquals(opened, returnedTwoPane)
    }

    /** 퍼센트 인코딩된 라우트 인자의 왕복 계약을 검증하는 테스트 전용 디코더. */
    private fun decodeRouteQueryArg(value: String): String =
        try {
            URLDecoder.decode(value.replace("+", "%2B"), Charsets.UTF_8.name())
        } catch (_: IllegalArgumentException) {
            value
        }

    @Test
    fun sourceChipsStackOnLargeFontOrNarrowWidth() {
        assertEquals(true, shouldStackSourceChips(availableWidthDp = 348f, fontScale = 1.0f))
        assertEquals(false, shouldStackSourceChips(availableWidthDp = 609f, fontScale = 1.0f))
        assertEquals(true, shouldStackSourceChips(availableWidthDp = 400f, fontScale = 1.2f))
        assertEquals(false, shouldStackSourceChips(availableWidthDp = 460f, fontScale = 1.2f))
        assertEquals(true, shouldStackSourceChips(availableWidthDp = 609f, fontScale = 1.3f))
    }

    @Test
    fun searchRouteEncodingHighlightsCoreRangesIndexAndJumpWork() {
        // 라우트 인코딩/디코딩: 빈 쿼리, 공백, 한글, 예약 문자(+, &, %, ?, #, /).
        assertEquals("conversation/demo-0", Routes.conversation("demo-0"))
        assertEquals("conversation/demo-0", Routes.conversation("demo-0", "   "))
        assertEquals("conversation/demo-0?query=weft", Routes.conversation("demo-0", "  weft  "))
        val tricky = "한글 + A&B 100% ?#/"
        val encoded = encodeRouteQueryArg(tricky)
        assertEquals(tricky, decodeRouteQueryArg(encoded))
        assertEquals("conversation/demo-0?query=$encoded", Routes.conversation("demo-0", tricky))
        assertEquals("bad%ZZ", decodeRouteQueryArg("bad%ZZ"))

        // UTF-16 범위 클램프·빈 구간 제거·겹침 병합.
        val clamped = clampUtf16Ranges(
            textLength = 10,
            ranges = listOf(
                uniffi.weft.SearchMatchRange(0u, 0u, 5u, 8u),
                uniffi.weft.SearchMatchRange(0u, 0u, 6u, 15u), // 겹침 + 상한 초과
                uniffi.weft.SearchMatchRange(0u, 0u, 4u, 2u),  // 역전
                uniffi.weft.SearchMatchRange(0u, 0u, 0u, 2u),
                uniffi.weft.SearchMatchRange(0u, 0u, 20u, 30u), // 범위 밖
            ),
        )
        assertEquals(listOf(ClampedMatchRange(0, 2), ClampedMatchRange(5, 10)), clamped)

        // 이모지 서로게이트 페어 포함 강조 AnnotatedString 범위 정합성.
        val emojiText = "😀 한글 Needle"
        val ffiRanges = uniffi.weft.searchMatchRanges(emojiText, "needle 한글")
        val passive = androidx.compose.ui.text.SpanStyle(fontWeight = androidx.compose.ui.text.font.FontWeight.W600)
        val active = androidx.compose.ui.text.SpanStyle(fontWeight = androidx.compose.ui.text.font.FontWeight.W700)
        val annotated = buildHighlightedTextFromFfi(
            text = emojiText,
            ranges = ffiRanges,
            highlightStyle = passive,
            activeMatchIndex = 1,
            activeHighlightStyle = active,
        )
        assertEquals(2, annotated.spanStyles.size)
        assertEquals("한글", emojiText.substring(annotated.spanStyles[0].start, annotated.spanStyles[0].end))
        assertEquals(passive, annotated.spanStyles[0].item)
        assertEquals("Needle", emojiText.substring(annotated.spanStyles[1].start, annotated.spanStyles[1].end))
        assertEquals(active, annotated.spanStyles[1].item)

        // 대화 내 인덱스: 제목 → 요약 → 마커 → 전사 조각(원문 토글 반영) + LazyColumn 인덱스 정합.
        val seg0 = Segment("corrected weft note", 0, 0.0, 2.0, false, 1_000L, 3_000L, "raw legacy text", userEdited = true)
        val seg1 = Segment("follow up WEFT", 1, 2.0, 4.0, false, 3_000L, 5_000L, null, userEdited = false)
        val marker = Marker(7L, "c1", 2_000L, MarkerKind.DECISION, "weft milestone", 0L)
        val conv = Conversation(
            id = "c1",
            createdAt = 1_000L,
            title = "Weft Plan",
            summary = "Summary mentions weft",
            segments = listOf(seg0, seg1),
            source = null,
            sttBackend = null,
            llmBackend = null,
            topics = emptyList(),
            fragment = true,
            speakerNames = emptyMap(),
        )
        val timeline = mergeConversationTimeline(conv.createdAt, conv.segments, listOf(marker))
        val items = buildConversationSearchItems(
            conversation = conv,
            jobsCount = 1,
            hasSuggestions = true,
            timeline = timeline,
            showRawIndices = emptySet(),
            markerText = { m -> markerDisplayText("Decision", m.note) },
        )
        // 0:header, 1:audio_bar, 2:job, 3:fragment, 4:summary_heading, 5:summary, 6:corrections, 7:transcript_heading, 8:seg_0, 9:mrk_7, 10:seg_1
        val indexed = indexConversationMatches("weft", items)
        assertEquals(5, indexed.totalCount)
        assertEquals(listOf(0, 5, 8, 9, 10), indexed.hits.map { it.listItemIndex })
        assertEquals(
            listOf("header", "summary", "seg_0", "mrk_7", "seg_1"),
            indexed.hits.map { it.itemKey },
        )

        // 원문 보기 토글 시 seg_0의 수정 전 원문("raw legacy text") 기준으로 검색 건수가 줄어든다.
        val rawItems = buildConversationSearchItems(
            conversation = conv,
            jobsCount = 1,
            hasSuggestions = true,
            timeline = timeline,
            showRawIndices = setOf(0),
            markerText = { m -> markerDisplayText("Decision", m.note) },
        )
        val rawIndexed = indexConversationMatches("weft", rawItems)
        assertEquals(4, rawIndexed.totalCount)
        assertEquals(listOf("header", "summary", "mrk_7", "seg_1"), rawIndexed.hits.map { it.itemKey })

        // 이전/다음 점프 순환 및 빈 결과 방어.
        assertEquals(-1, nextSearchHitIndex(0, 0, 1))
        assertEquals(0, nextSearchHitIndex(-1, 5, 1))
        assertEquals(4, nextSearchHitIndex(-1, 5, -1))
        assertEquals(1, nextSearchHitIndex(0, 5, 1))
        assertEquals(0, nextSearchHitIndex(4, 5, 1))
        assertEquals(4, nextSearchHitIndex(0, 5, -1))
        assertEquals(3, nextSearchHitIndex(4, 5, -1))

        // 목록 검색 스니펫: summary 우선 → preview → 필요 시 본문 전사 조각 로드 → 제목만 일치 시 null.
        val sumHit = ConversationSummary("s1", 10L, "Title", "This summary highlights Weft clearly", 1_000L, null, false, "")
        var loaded = 0
        val s1 = buildConversationListSearchSnippet(sumHit, "weft") { loaded++; conv }
        assertEquals(0, loaded)
        assertEquals(true, s1 != null && s1.matches.isNotEmpty())

        val prevHit = sumHit.copy(summary = "unrelated summary", preview = "preview has weft keyword")
        val s2 = buildConversationListSearchSnippet(prevHit, "weft") { loaded++; conv }
        assertEquals(0, loaded)
        assertEquals(true, s2 != null && s2.matches.isNotEmpty())

        val segFallback = sumHit.copy(summary = "unrelated", preview = "")
        val s3 = buildConversationListSearchSnippet(segFallback, "legacy") { loaded++; conv.copy(segments = listOf(seg0.copy(text = "spoken legacy token"))) }
        assertEquals(1, loaded)
        assertEquals(true, s3 != null && s3.text.contains("legacy"))

        val titleOnly = sumHit.copy(summary = "unrelated", preview = "")
        assertNull(buildConversationListSearchSnippet(titleOnly, "missing") { conv })
    }

    @Test
    fun searchScrollOffsetLeavesTopMarginClampedToQuarterViewport() {
        assertEquals(0, computeSearchScrollOffsetPx(viewportHeightPx = 0, topMarginPx = 96))
        assertEquals(0, computeSearchScrollOffsetPx(viewportHeightPx = 400, topMarginPx = 0))
        assertEquals(-96, computeSearchScrollOffsetPx(viewportHeightPx = 600, topMarginPx = 96))
        assertEquals(-50, computeSearchScrollOffsetPx(viewportHeightPx = 200, topMarginPx = 96))
    }
}
