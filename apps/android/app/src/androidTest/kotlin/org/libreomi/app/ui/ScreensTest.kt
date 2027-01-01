package org.libreomi.app.ui

import android.Manifest
import android.accessibilityservice.AccessibilityService
import android.app.ActivityManager
import android.app.NotificationManager
import android.content.ClipboardManager
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.res.Configuration
import android.os.Build
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasAnySibling
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isDialog
import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.lifecycle.Lifecycle
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.time.LocalDateTime
import java.time.ZoneOffset
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeFalse
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.libreomi.app.App
import org.libreomi.app.BuildConfig
import org.libreomi.app.R
import org.libreomi.app.demo.Demo
import org.libreomi.app.demo.DemoActivity
import org.libreomi.app.demo.DemoDevice
import org.libreomi.app.demo.DemoModels
import org.libreomi.app.demo.DemoSession
import org.libreomi.app.demo.demoBackup
import org.libreomi.app.inference.COHERE_NANO_MODEL_ID
import org.libreomi.app.inference.ModelState
import org.libreomi.app.inference.SENSE_VOICE_MODEL_ID
import org.libreomi.app.inference.TINYASR_EN_ID
import org.libreomi.app.inference.TINYASR_KO_ID
import org.libreomi.app.inference.TINYASR_LID_ID
import org.libreomi.app.inference.TINYASR_MODEL_ID
import org.libreomi.app.inference.TINYASR_VAD_ID
import org.libreomi.app.platform.McpService
import uniffi.weft.ActiveJob
import uniffi.weft.Backend
import uniffi.weft.ButtonAction
import uniffi.weft.CloudLlm
import uniffi.weft.ImportMode
import uniffi.weft.QueueInfo
import uniffi.weft.QueueProgress
import uniffi.weft.ReplacementRule
import uniffi.weft.SdPending
import uniffi.weft.SecretKey
import uniffi.weft.StageProgress

/**
 * 진짜 코어와 저장소, 대역 기기로 주요 흐름을 움직인다. 앱의 기록을 지어낸 자료로 바꾸므로
 * 에뮬레이터에서만 돌린다. 실행 방법은 docs/11-ui-guide.md §9에 있다.
 */
@OptIn(ExperimentalTestApi::class)
@RunWith(AndroidJUnit4::class)
class ScreensTest {
    @get:Rule
    val compose = createEmptyComposeRule()

    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val app = instrumentation.targetContext.applicationContext as App
    private val data = app.graph.data
    private var scenario: ActivityScenario<DemoActivity>? = null

    @Before
    fun prepare() {
        // 대역은 프로세스에 하나라 앞 시험의 상태가 남는다.
        DemoDevice.forget()
        DemoSession.paused.value = false
        val permissions = buildList {
            add(Manifest.permission.RECORD_AUDIO)
            if (Build.VERSION.SDK_INT >= 31) {
                add(Manifest.permission.BLUETOOTH_SCAN)
                add(Manifest.permission.BLUETOOTH_CONNECT)
            } else {
                add(Manifest.permission.ACCESS_FINE_LOCATION)
            }
            if (Build.VERSION.SDK_INT >= 33) add(Manifest.permission.POST_NOTIFICATIONS)
        }
        for (permission in permissions) instrumentation.uiAutomation.grantRuntimePermission(app.packageName, permission)
        runBlocking {
            data.io { importBackup(demoBackup(System.currentTimeMillis()), ImportMode.REPLACE) }
            data.updateSettings {
                copy(
                    stt = Backend.ON_DEVICE, llm = Backend.ON_DEVICE, appLanguage = "en",
                    rationaleShown = true, batteryPromptShown = true,
                )
            }
        }
    }

    @After
    fun close() {
        scenario?.close()
    }

    private fun open(fail: Boolean = false) {
        scenario = ActivityScenario.launch(Intent(app, DemoActivity::class.java).putExtra("fail", fail))
    }

    private fun shell(command: String) = instrumentation.uiAutomation.executeShellCommand(command).use {
        android.os.ParcelFileDescriptor.AutoCloseInputStream(it).readBytes().decodeToString()
    }

    /** 시스템 화면에 다녀온 것처럼 화면을 다시 앞으로 올린다. */
    private fun comeBack() {
        scenario?.moveToState(Lifecycle.State.STARTED)
        scenario?.moveToState(Lifecycle.State.RESUMED)
    }

    private fun waitFor(matcher: SemanticsMatcher, millis: Long = 10_000) = compose.waitUntilAtLeastOneExists(matcher, millis)

    private fun tap(text: String) {
        waitFor(hasText(text))
        compose.onAllNodesWithText(text).onFirst().performClick()
    }

    /** 탭 이름은 화면 제목으로도 쓰인다. 탭 바가 나중에 온다. */
    private fun tab(name: String) {
        waitFor(hasText(name))
        compose.onAllNodesWithText(name).onLast().performClick()
    }

    @Test
    fun firstRunExplainsBeforeAskingAndIsShownOnce() {
        runBlocking { data.updateSettings { copy(rationaleShown = false) } }
        open()
        waitFor(hasText("Privacy and permissions"))
        tap("Continue")
        waitFor(hasText("Ready when you are"))
        assertTrue(data.settings.value.rationaleShown)
        scenario?.recreate()
        waitFor(hasText("Ready when you are"))
    }

    private fun scrollToAndTap(text: String) {
        val target = hasText(text)
        if (compose.onAllNodes(target).fetchSemanticsNodes().isEmpty() &&
            compose.onAllNodes(hasScrollToNodeAction()).fetchSemanticsNodes().isNotEmpty()
        ) {
            compose.onAllNodes(hasScrollToNodeAction()).onFirst().performScrollToNode(target)
        }
        waitFor(target)
        compose.onAllNodesWithText(text).onFirst().performScrollTo().performClick()
    }

    @Test
    fun recordingWithADeviceShowsSegmentsAndStops() {
        open()
        scrollToAndTap("Find device")
        compose.waitUntil(10_000) { DemoDevice.scan.value.found.isNotEmpty() }
        scrollToAndTap("Connect")
        waitFor(hasText("Connected"))
        scrollToAndTap("Start listening")
        waitFor(hasText("Sounds good. Let's meet at ten in the morning."))
        tap("Stop listening")
        // 사용자가 끄면 일시 중지라 시작 버튼이 다시 켜는 버튼이 된다(FD-2).
        waitFor(hasText("Turn on recording"))
        scrollToAndTap("Disconnect")
        waitFor(hasText("Saved, not connected"))
    }

    @Test
    fun aBacklogIsOneTapAwayAndLastValuesRemain() {
        open()
        tap("Find device")
        tap("Connect")
        waitFor(hasText("12m 34s waiting to sync"))
        tap("Sync")
        waitFor(hasText("Syncing", substring = true))
        compose.waitUntilDoesNotExist(hasText("waiting to sync", substring = true) or hasText("Syncing", substring = true), 15_000)
        tap("Device settings")
        waitFor(hasText("0 MB used, 486 MB free", substring = true))
        compose.onAllNodesWithText("Disconnect").onLast().performScrollTo().performClick()
        waitFor(hasText("Last known values"))
        compose.onNodeWithText("18%").assertExists()
        compose.onAllNodesWithContentDescription("Back").onFirst().performClick()
        waitFor(hasText("Last seen Today", substring = true))
    }

    @Test
    fun turningRecordingOffIsShownUntilTurnedOnAgain() {
        open()
        tap("Find device")
        tap("Connect")
        tap("Start listening")
        tap("Stop listening")
        waitFor(hasText("Recording is off"))
        compose.onNodeWithText("Disconnect").performClick()
        waitFor(hasText("Saved, not connected"))
        compose.onNodeWithText("Recording is off").assertExists()
        tap("Turn on recording")
        compose.waitUntilDoesNotExist(hasText("Recording is off"), 5_000)
        waitFor(hasText("Ready when you are"))
    }

    /** 넓은 창은 하단 탭 대신 옆 레일을 쓴다. 눕혀도 듣기가 이어지고 상태가 보인다. */
    @Test
    fun aWideWindowKeepsTheTabsAndTheRecordingState() {
        open()
        tap("Record with this phone")
        waitFor(hasText("Listening"))
        scenario?.onActivity { it.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE }
        compose.waitUntil(10_000) { app.resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE }
        waitFor(hasText("Sounds good. Let's meet at ten in the morning."))
        compose.onNodeWithText("Listening").assertIsDisplayed()
        // 레일은 화면보다 앞에 온다.
        compose.onAllNodesWithText("Tasks").onFirst().performClick()
        waitFor(hasContentDescription("Add task"))
        compose.onAllNodesWithText("Live").onFirst().performClick()
        tap("Stop listening")
        waitFor(hasText("Ready when you are"))
    }

    @Test
    fun historySearchFindsAndDeleteAsksFirst() {
        open()
        tab("History")
        waitFor(hasText("Garden planning"))
        compose.onNodeWithContentDescription("Search").performClick()
        compose.onNode(hasSetTextAction()).performTextInput("garden")
        compose.waitUntilDoesNotExist(hasText("주말 모임 준비"), 10_000)
        tap("Garden planning")
        waitFor(hasContentDescription("More options"))
        val before = count()
        compose.onNodeWithContentDescription("More options").performClick()
        tap("Delete")
        waitFor(hasText("Delete conversations?"))
        tap("Cancel")
        assertEquals(before, count())
        compose.onNodeWithContentDescription("More options").performClick()
        tap("Delete")
        waitFor(hasText("Delete conversations?"))
        compose.onNodeWithText("Delete").performClick()
        compose.waitUntil(10_000) { count() == before - 1 }
    }

    private fun count() = runBlocking { data.io { conversations("", UInt.MAX_VALUE, 0u).size } }

    @Test
    fun editedTitlesAreSaved() {
        open()
        tab("History")
        tap("Garden planning")
        waitFor(hasContentDescription("Edit title and summary"))
        compose.onNodeWithContentDescription("Edit title and summary").performClick()
        compose.onNode(hasSetTextAction() and hasText("Garden planning")).performTextReplacement("Spring garden")
        tap("Save")
        waitFor(hasText("Spring garden"))
        assertTrue(runBlocking { data.io { conversations("Spring garden", 5u, 0u) } }.isNotEmpty())
    }

    @Test
    fun aTaskCannotBeSavedWithoutATitle() {
        open()
        tab("Tasks")
        waitFor(hasContentDescription("Add task"))
        compose.onNodeWithContentDescription("Add task").performClick()
        compose.onNodeWithText("Save").assertIsNotEnabled()
        compose.onNode(hasSetTextAction() and hasText("Title")).performTextInput("Water the plants")
        tap("Save")
        waitFor(hasText("Water the plants"))
    }

    @Test
    fun aStoredKeyIsNeverShownAgain() {
        val before = runBlocking { data.io { hasSecret(SecretKey.GEMINI) } }
        assumeFalse("이미 넣은 키를 덮어쓰지 않는다", before)
        runBlocking { data.updateSettings { copy(stt = Backend.CLOUD) } }
        try {
            open()
            tab("Settings")
            waitFor(hasText("On-device models"))
            compose.onAllNodesWithText("Processing").onLast().performClick()
            waitFor(hasText("API key"))
            compose.onNode(hasSetTextAction() and hasText("API key")).performScrollTo().performTextInput("made-up-key")
            compose.onNodeWithText("Save").performScrollTo().performClick()
            waitFor(hasText("Saved. It is not shown again", substring = true))
            compose.onNodeWithText("made-up-key", substring = true).assertDoesNotExist()
            assertTrue(runBlocking { data.io { hasSecret(SecretKey.GEMINI) } })
            // 받아 둔 모델은 키보다 먼저 있던 수 GB짜리 파일이라 읽지 않는다.
            val stored = app.dataDir.walk().onEnter { it.name != "models" }.filter { it.isFile }.any { "made-up-key" in it.readText(Charsets.ISO_8859_1) }
            assertFalse(stored)
        } finally {
            runBlocking { data.io { setSecret(SecretKey.GEMINI, "") } }
        }
    }

    @Test
    fun aNotePathIsCheckedBeforeItIsSaved() {
        val before = data.settings.value
        // 닿지 않는 폴더라 노트는 쓰이지 않는다.
        runBlocking { data.updateSettings { copy(vaultFolder = "content://nowhere/tree/none", notePathRule = "", dailyNotes = true) } }
        try {
            open()
            tab("Settings")
            tap("Markdown notes")
            waitFor(hasText("Example: Daily/", substring = true))
            val field = hasSetTextAction() and hasText("Conversation note path")
            compose.onNode(field).performScrollTo().performTextReplacement("Notes/{when} {title}")
            waitFor(hasText("{when} is not one of the tokens below."))
            compose.onNodeWithText("Save").assertIsNotEnabled()
            compose.onNode(field).performTextReplacement("Notes/{title}")
            waitFor(hasText("Example: Notes/Weekly plan.md"))
            compose.onNodeWithText("Save").performScrollTo().performClick()
            compose.waitUntil(5_000) { data.settings.value.notePathRule == "Notes/{title}" }
            waitFor(hasText("Use default"))
            compose.onNodeWithText("Use default").performScrollTo().performClick()
            compose.waitUntil(5_000) { data.settings.value.notePathRule.isEmpty() }
        } finally {
            runBlocking { data.updateSettings { before } }
        }
    }

    /** 다른 앱의 서비스는 막혔지만 자기 것은 돌려준다. */
    @Suppress("DEPRECATION")
    private fun mcpServiceRuns() = app.getSystemService(ActivityManager::class.java).getRunningServices(Int.MAX_VALUE)
        .any { it.service.className == McpService::class.java.name && it.foreground }

    @Test
    fun anMcpTokenIsShownOnceAndCanBeRevoked() {
        val before = data.settings.value
        try {
            runBlocking { data.io { mcpRevokeToken() } }
            open()
            tab("Settings")
            tap("AI assistant access")
            tap("Allow access")
            // 에뮬레이터에는 Tailscale이 없다.
            waitFor(hasText("No Tailscale address", substring = true))
            // 녹음하지 않아도 프로세스를 붙드는 서비스가 켜고 끄는 것을 따른다.
            compose.waitUntil(5_000) { mcpServiceRuns() }
            tap("Allow access")
            compose.waitUntil(5_000) { !mcpServiceRuns() }
            tap("Create token")
            waitFor(hasText("It is not shown again", substring = true))
            tap("Done")
            waitFor(hasText("Token created"))
            tap("Revoke")
            waitFor(hasText("Revoke the token?"))
            compose.onAllNodesWithText("Revoke").onLast().performClick()
            waitFor(hasText("No token"))
        } finally {
            runBlocking {
                data.io { mcpRevokeToken() }
                data.updateSettings { before }
            }
        }
    }

    @Test
    fun aShortExchangeIsMarkedAndCanBeKept() {
        open()
        tab("History")
        waitFor(hasText("Short exchange", substring = true))
        compose.onNode(hasText("Short exchange", substring = true)).performClick()
        tap("Treat as a conversation")
        compose.waitUntil(5_000) { !runBlocking { data.io { conversation("demo-2") } }!!.fragment }
        compose.onNodeWithText("Treat as a conversation").assertDoesNotExist()
    }

    @Test
    fun termsAreCleanedAndShownAgain() {
        val before = data.settings.value
        runBlocking { data.updateSettings { copy(terms = emptyList()) } }
        try {
            open()
            tab("Settings")
            waitFor(hasText("On-device models"))
            compose.onAllNodesWithText("Processing").onLast().performClick()
            val field = hasSetTextAction() and hasText("One per line")
            waitFor(field)
            compose.onNode(field).performScrollTo().performTextInput("LibreOmi\n\n김하늘\nlibreomi")
            compose.onNodeWithText("Save").performScrollTo().performClick()
            compose.waitUntil(5_000) { data.settings.value.terms == listOf("LibreOmi", "김하늘") }
            waitFor(field and hasText("LibreOmi\n김하늘"))
        } finally {
            runBlocking { data.updateSettings { before } }
        }
    }

    @Test
    fun downloadingAModelAsksWithNameAndSize() {
        open()
        tab("Settings")
        tap("On-device models")
        tap("Download")
        waitFor(hasText("Download Demo Transcribe Nano?"))
        compose.onNodeWithText("The download is 516 MB.", substring = true).assertIsDisplayed()
        tap("Cancel")
        compose.onNodeWithText("Download Demo Transcribe Nano?").assertDoesNotExist()
        compose.onAllNodesWithContentDescription("Back").onFirst().performClick()
        waitFor(hasText("On-device models"))
    }

    @Test
    fun unusedModelsCanBeDeleted() {
        open()
        tab("Settings")
        tap("On-device models")
        waitFor(hasText("demo-retired-model"))
        compose.onAllNodesWithText("Delete").onLast().performScrollTo().performClick()
        waitFor(hasText("Delete demo-retired-model?"))
        compose.onAllNodesWithText("Delete").onLast().performClick()
        compose.waitUntilDoesNotExist(hasText("demo-retired-model"), 10_000)
    }

    @Test
    fun aWaitingRecordingIsDeletedOnlyAfterAsking() {
        val core = app.graph.core
        // 가져오기는 앞선 실행이 남긴 녹음을 지우지 않는다.
        core.recordings().forEach { core.deleteRecording(it.id) }
        core.sdStart(SdPending(20u, 0u, 88_000u, 11u, false))
        val block = ByteArray(440).also { it[0] = 80 }
        repeat(200) { core.onSdPacket(block) }
        core.onSdPacket(byteArrayOf(100))
        compose.waitUntil(10_000) { core.recordings().size == 1 }
        core.sdCleared(true)
        open()
        tab("Settings")
        waitFor(hasText("Processing queue"))
        compose.onNodeWithText("Processing queue").performScrollTo().performClick()
        waitFor(hasText("(estimated) · SD card", substring = true))
        tap("Delete recording")
        tap("Cancel")
        assertEquals(1, core.recordings().size)
        tap("Delete recording")
        tap("Delete")
        compose.waitUntil(10_000) { core.recordings().isEmpty() }
        waitFor(hasText("Nothing is waiting"))
    }

    @Test
    fun queueSummaryTextFormatsBothLanguagesAndSeparatesHeld() {
        val en = app.withLanguage("en").resources
        val ko = app.withLanguage("ko").resources
        val empty = QueueProgress(
            0u, 0u, 0u, 0u, null, null,
            StageProgress(0u, 0u, 0u, 0u), StageProgress(0u, 0u, 0u, 0u), StageProgress(0u, 0u, 0u, 0u),
            emptyList(),
        )
        assertEquals("Nothing is waiting", queueSummaryText(en, empty))
        assertEquals("대기 중인 작업이 없습니다", queueSummaryText(ko, empty))

        val noSamples = empty.copy(
            active = 1u, queued = 19u, held = 2u, progress = 0.0f,
            transcribe = StageProgress(0u, 1u, 19u, 2u),
            activeJobs = listOf(ActiveJob("a", "transcribe", "r", 0L, null, 60_000L)),
        )
        assertEquals("Processing (0/20) · Stopped: 2", queueSummaryText(en, noSamples))
        assertEquals("처리 중 (0/20) · 보류 2건", queueSummaryText(ko, noSamples))

        val withEta = noSamples.copy(completed = 7u, queued = 12u, progress = 0.35f, etaMs = 240_000L)
        assertEquals("Processing 35% (7/20) · About 4m 0s left · Stopped: 2", queueSummaryText(en, withEta))
        assertEquals("처리 중 35% (7/20) · 약 4분 0초 남음 · 보류 2건", queueSummaryText(ko, withEta))

        val heldOnly = empty.copy(held = 2u, transcribe = StageProgress(0u, 0u, 0u, 2u))
        assertEquals("Stopped items: 2", queueSummaryText(en, heldOnly))
        assertEquals("멈춘 작업 2개", queueSummaryText(ko, heldOnly))
    }

    @Test
    fun aLargeQueueShowsProgressCardAndRecordingDuration() {
        val core = app.graph.core
        val previous = data.settings.value
        val done = java.util.concurrent.atomic.AtomicBoolean(false)
        val server = java.net.ServerSocket(0, 8, java.net.InetAddress.getByName("127.0.0.1"))
        val worker = kotlin.concurrent.thread(isDaemon = true) {
            while (!done.get() && !server.isClosed) {
                try {
                    server.accept().use { socket ->
                        val reader = socket.getInputStream().bufferedReader()
                        val requestLine = reader.readLine() ?: return@use
                        while (!reader.readLine().isNullOrEmpty()) {
                            // 헤더를 비운다.
                        }
                        val (code, body) = when {
                            requestLine.startsWith("DELETE ") -> "204 No Content" to ""
                            done.get() -> "200 OK" to """{"status":"done","segments":[{"text":"ok","speaker_id":0,"start_at":0,"end_at":1000}]}"""
                            else -> "200 OK" to """{"status":"running","progress":0.5}"""
                        }
                        val bytes = body.toByteArray()
                        val out = socket.getOutputStream()
                        out.write("HTTP/1.1 $code\r\nContent-Type: application/json\r\nContent-Length: ${bytes.size}\r\nConnection: close\r\n\r\n".toByteArray())
                        out.write(bytes)
                        out.flush()
                    }
                } catch (_: java.io.IOException) {
                    // 서버를 닫는 중이다.
                }
            }
        }
        try {
            core.recordings().forEach { core.deleteRecording(it.id) }
            runBlocking {
                data.io { setSecret(SecretKey.SERVER_TOKEN, "tok") }
                data.updateSettings { copy(stt = Backend.SERVER, serverUrl = "http://127.0.0.1:${server.localPort}") }
            }
            val block = ByteArray(440).also { it[0] = 80 }
            repeat(2) {
                core.sdStart(SdPending(20u, 0u, 88_000u, 11u, false))
                repeat(200) { core.onSdPacket(block) }
                core.onSdPacket(byteArrayOf(100))
                val target = it + 1
                compose.waitUntil(10_000) { core.recordings().size >= target }
                core.sdCleared(true)
            }
            open()
            tab("Settings")
            waitFor(hasText("Processing queue"))
            compose.onNodeWithText("Processing queue").performScrollTo().performClick()
            waitFor(hasText("Processing… 50%"))
            waitFor(hasText("Estimating time left…"))
            waitFor(hasText("Transcribe 2 · Summarize 0 · Notes 0"))
            waitFor(hasText("25% · 0 / 2 done"))
            waitFor(hasText("(estimated) · SD card · ", substring = true))
        } finally {
            done.set(true)
            server.close()
            worker.join(1_000)
            core.recordings().forEach { core.deleteRecording(it.id) }
            runBlocking {
                data.io { setSecret(SecretKey.SERVER_TOKEN, "") }
                data.updateSettings { previous }
            }
        }
    }

    @Test
    fun aFailedSdSyncCanBeTriedAgainAndErasingAsksFirst() {
        DemoDevice.connect("00:11:22:33:44:55", "Omi Demo")
        open()
        tap("Device settings")
        waitFor(hasText("SD card sync"))
        compose.onNodeWithText("SD card sync").performScrollTo().performClick()
        waitFor(hasText("12m 34s of audio (6 MB)"))
        Demo.fail = true
        tap("Sync")
        waitFor(hasText("Omi stopped sending data."))
        compose.onNodeWithText("Recordings that did not arrive are still on the device.").assertExists()
        Demo.fail = false
        tap("Try again")
        tap("Sync")
        waitFor(hasText("Keep Omi close to the phone."))
        tap("Cancel")
        waitFor(hasText("12m 34s of audio (6 MB)"))
        tap("Sync")
        waitFor(hasText("Synced. Transcription continues in the queue."), 15_000)

        tap("Erase recordings on Omi")
        tap("Cancel")
        waitFor(hasText("Synced. Transcription continues in the queue."))
        tap("Erase recordings on Omi")
        tap("Erase")
        waitFor(hasText("There are no recordings to sync."))
    }

    /** 받은 모델이 없어 답하지 못한다. 다시 해도 같은 질문이 두 번 남지 않는다. */
    @Test
    fun aFailedQuestionExplainsAndIsNotDoubledByRetrying() {
        open()
        waitFor(hasContentDescription("Ask"))
        compose.onNodeWithContentDescription("Ask").performClick()
        waitFor(hasText("Ask about your conversations"))
        compose.onNodeWithContentDescription("Send").assertIsNotEnabled()
        compose.onNode(hasSetTextAction()).performTextInput("  When do we meet?  ")
        // 키보드가 올라오는 동안 버튼이 움직여 좌표로 누르면 빗나간다.
        compose.onNodeWithContentDescription("Send").performSemanticsAction(SemanticsActions.OnClick)
        waitFor(hasText("Try again"))
        fun chat() = runBlocking { data.io { chat(10u) } }
        val first = chat().single()
        assertEquals("When do we meet?", first.text)
        tap("Try again")
        compose.waitUntil(10_000) { chat().singleOrNull()?.let { it.id != first.id } == true }
        waitFor(hasText("Try again"))
        assertEquals(listOf("When do we meet?"), chat().map { it.text })
    }

    @Test
    fun theLanguageChangesWithoutARestart() {
        open()
        waitFor(hasText("Ready when you are"))
        runBlocking { data.updateSettings { copy(appLanguage = "ko") } }
        waitFor(hasText("설정"))
        compose.onNodeWithText("Ready when you are").assertDoesNotExist()
        // 채널 이름도 따라간다. 시스템 설정에 보이는 것이다.
        val manager = app.getSystemService(NotificationManager::class.java)
        val korean = app.withLanguage("ko").getString(R.string.channel_session)
        compose.waitUntil(5_000) { manager.getNotificationChannel("session").name == korean }
    }

    @Test
    fun onlyAnswersAndRemindersInterrupt() {
        val manager = app.getSystemService(NotificationManager::class.java)
        compose.waitUntil(5_000) { manager.notificationChannels.size >= 5 }
        val importance = manager.notificationChannels.associate { it.id to it.importance }
        assertEquals(
            mapOf(
                "session" to NotificationManager.IMPORTANCE_LOW,
                "mcp" to NotificationManager.IMPORTANCE_LOW,
                "device" to NotificationManager.IMPORTANCE_DEFAULT,
                "ai_responses" to NotificationManager.IMPORTANCE_HIGH,
                "task_reminders" to NotificationManager.IMPORTANCE_HIGH,
            ),
            importance,
        )
        assertEquals(
            setOf("ai_responses", "task_reminders"),
            manager.notificationChannels.filter { it.canShowBadge() }.map { it.id }.toSet(),
        )
    }

    private fun exempt(on: Boolean) = shell("cmd deviceidle whitelist ${if (on) "+" else "-"}${app.packageName}")

    @Test
    fun theBatteryScreenFollowsTheSystemAndCopiesTheGuide() {
        exempt(false)
        try {
            open()
            tab("Settings")
            waitFor(hasText("Battery optimization"))
            compose.onNodeWithText("Battery optimization").performScrollTo().performClick()
            waitFor(hasText("Tap to ask Android for an exemption"))
            exempt(true)
            comeBack()
            waitFor(hasText("Weft is exempt"))
            compose.onNodeWithText("Tap to ask Android for an exemption").assertDoesNotExist()
            compose.onNodeWithText("Copy link").performScrollTo().performClick()
            val url = "https://dontkillmyapp.com/${Vendor.of(Build.MANUFACTURER).page}"
            compose.waitUntil(5_000) {
                var copied: String? = null
                scenario?.onActivity {
                    copied = it.getSystemService(ClipboardManager::class.java).primaryClip?.getItemAt(0)?.text?.toString()
                }
                copied == url
            }
        } finally {
            exempt(false)
        }
    }

    @Test
    fun theBatteryQuestionComesOnceAndNeverBlocksRecording() {
        exempt(false)
        runBlocking { data.updateSettings { copy(batteryPromptShown = false) } }
        open()
        tap("Record with this phone")
        waitFor(hasText("Keep recording with the screen off?"))
        assertTrue("보이기 전에 남겨 두 번 묻지 않는다", data.settings.value.batteryPromptShown)
        tap("Not now")
        waitFor(hasText("Listening"))
        tap("Stop listening")
        tap("Record with this phone")
        waitFor(hasText("Listening"))
        compose.onNodeWithText("Keep recording with the screen off?").assertDoesNotExist()
        tap("Stop listening")
        waitFor(hasText("Ready when you are"))
    }

    /** 걸어 둔 알람이 정확한지는 시스템의 목록에서 본다. */
    private fun armedExactly(): Boolean {
        val alarms = shell("dumpsys alarm").split(Regex("(?=\\bRTC_WAKEUP #|\\bELAPSED_WAKEUP #|\\bRTC #|\\bELAPSED #)"))
        val ours = alarms.filter { "ReminderReceiver" in it && "window=" in it }
        assertTrue("걸어 둔 알람이 없다", ours.isNotEmpty())
        return Regex("""window=(\S+)""").find(ours.first())!!.groupValues[1] == "0"
    }

    /**
     * 허락과 설정이 모두 있을 때만 정확한 알람을 쓴다. 허락을 거두면 시스템이 앱을 죽이므로 한 시험에서 허락하지
     * 않은 때부터 차례로 본다.
     */
    @Test
    fun exactRemindersNeedBothThePermissionAndTheSwitch() {
        assumeTrue(Build.VERSION.SDK_INT >= 33)
        assumeFalse("앞선 실행이 허락을 남겼다. 앱을 지우고 다시 한다", app.canUseExactAlarms())
        val reminders = app.graph.reminders
        fun choose(exact: Boolean) = runBlocking {
            data.updateSettings { copy(exactTaskReminders = exact, notifyTaskReminders = true) }
            reminders.sync()
        }
        choose(exact = true)
        assertFalse("허락이 없으면 부정확한 알람으로 건다", armedExactly())
        choose(exact = false)

        open()
        tab("Settings")
        waitFor(hasText("Exact reminders"))
        compose.onNodeWithText("Needs the Alarms & reminders permission").assertExists()
        // 허락하지 않고 돌아오면 켜지지 않는다.
        val denied = hasText("Reminders stay approximate until the permission is on.")
        for (allow in listOf(false, true)) {
            // 앞의 안내가 스위치를 가린다.
            compose.waitUntilDoesNotExist(denied, 15_000)
            compose.onNodeWithText("Exact reminders").performScrollTo().performClick()
            tap("Open settings")
            compose.waitUntil(10_000) { scenario?.state != Lifecycle.State.RESUMED }
            if (allow) shell("appops set ${app.packageName} SCHEDULE_EXACT_ALARM allow")
            instrumentation.uiAutomation.performGlobalAction(AccessibilityService.GLOBAL_ACTION_BACK)
            compose.waitUntil(10_000) { scenario?.state == Lifecycle.State.RESUMED }
            if (allow) {
                compose.waitUntil(5_000) { data.settings.value.exactTaskReminders }
                waitFor(hasText("Alerts at the exact minute"))
            } else {
                waitFor(denied)
                assertFalse(data.settings.value.exactTaskReminders)
            }
        }
        choose(exact = true)
        assertTrue(armedExactly())
        choose(exact = false)
        assertFalse(armedExactly())
    }

    @Test
    fun theAboutScreenNamesTheBuildAndCopiesIt() {
        open()
        tab("Settings")
        waitFor(hasText("About Weft"))
        compose.onNodeWithText("About Weft").performScrollTo().performClick()
        waitFor(hasText("Copy all"))
        assertTrue(BuildConfig.BUILD, Regex("[0-9a-f]{8,}(-dirty)?, \\d{4}-\\d{2}-\\d{2}").matches(BuildConfig.BUILD))
        for (value in listOf("${BuildConfig.VERSION_NAME} (${BuildConfig.VERSION_CODE})", BuildConfig.BUILD)) {
            compose.onNodeWithText(value).performScrollTo().assertIsDisplayed()
        }
        compose.onNodeWithText("Copy all").performScrollTo().performClick()
        compose.waitForIdle()
        var copied = ""
        scenario!!.onActivity {
            copied = it.getSystemService(ClipboardManager::class.java).primaryClip?.getItemAt(0)?.text.toString()
        }
        assertTrue(copied, "Build: ${BuildConfig.BUILD}" in copied)
    }

    @Test
    fun thePrivacyScreenShowsWhatIsAllowed() {
        exempt(false)
        open()
        tab("Settings")
        waitFor(hasText("Privacy and permissions"))
        compose.onNodeWithText("Privacy and permissions").performScrollTo().performClick()
        fun row(title: String, status: String) = waitFor(hasText(title) and hasText("$status\n", substring = true))
        row(if (Build.VERSION.SDK_INT >= 31) "Bluetooth" else "Bluetooth (location permission)", "Allowed")
        row("Phone microphone", "Allowed")
        // 누를 것이 없는 행은 제목과 설명이 따로 읽힌다.
        fun plain(status: String) = compose.onNodeWithText("$status\n", substring = true).assertExists()
        if (Build.VERSION.SDK_INT >= 33) row("Notifications", "Allowed") else plain("Not needed on this Android version")
        plain("Granted automatically")
        row("Battery optimization", "Not allowed")
        exempt(true)
        try {
            comeBack()
            row("Battery optimization", "Allowed")
        } finally {
            exempt(false)
        }
    }

    @Test
    fun openingTheAppClearsAnswersButNotDeviceAlerts() {
        val manager = app.getSystemService(NotificationManager::class.java)
        app.graph.notifications.answer("q", "a")
        app.graph.notifications.disconnected()
        fun channels() = manager.activeNotifications.map { it.notification.channelId }.toSet()
        compose.waitUntil(5_000) { channels() == setOf("ai_responses", "device") }
        open()
        compose.waitUntil(5_000) { channels() == setOf("device") }
        app.graph.notifications.clearDisconnected()
    }

    @Test
    fun datesFollowTheCalendarAndTheLanguage() {
        val now = LocalDateTime.of(2026, 12, 24, 0, 30)
        fun text(language: String, at: LocalDateTime, form: Clock.(Long) -> String) =
            Clock(app.withLanguage(language).resources, now.toInstant(ZoneOffset.UTC).toEpochMilli(), ZoneOffset.UTC)
                .form(at.toInstant(ZoneOffset.UTC).toEpochMilli())
        assertEquals("Today 00:10", text("en", now.minusMinutes(20)) { past(it) })
        // 40분 전이지만 날짜로는 어제다.
        assertEquals("Yesterday", text("en", now.minusMinutes(40)) { past(it) })
        assertEquals("3일 전", text("ko", now.minusDays(3)) { past(it) })
        assertEquals("내일 00:30", text("ko", now.plusDays(1)) { due(it) })
        assertEquals("Sunday 00:30", text("en", now.plusDays(3)) { due(it) })
        assertEquals("2027년 1월 3일 00:30", text("ko", now.plusDays(10)) { due(it) })

        val start = LocalDateTime.of(2026, 12, 23, 23, 55, 10)
        assertEquals("Today 00:10:05–00:12:30", text("en", now.minusMinutes(20).plusSeconds(5)) { historyRange(it, 145_000L) })
        assertEquals("Today 00:10:05", text("en", now.minusMinutes(20).plusSeconds(5)) { historyRange(it, 0L) })
        assertEquals("Yesterday 23:55:10–00:12:05", text("en", start) { historyRange(it, 1_015_000L) })
        assertEquals("어제 23:55:10–00:12:05", text("ko", start) { historyRange(it, 1_015_000L) })
        assertEquals("3일 전 00:30:07–00:31:07", text("ko", now.minusDays(3).plusSeconds(7)) { historyRange(it, 60_000L) })
        assertEquals("2026. 12. 14. 00:30:00", text("ko", now.minusDays(10)) { historyRange(it, 0L) })
        assertEquals("2026년 12월 23일 23:55:10–00:12:05", text("ko", start) { fullRange(it, 1_015_000L) })
        assertEquals("December 23, 2026 23:55:10", text("en", start) { fullRange(it, 0L) })
        assertEquals("23:55:10", text("ko", start) { timeWithSeconds(it) })
    }

    @Test
    fun historyAndConversationDetailShowSecondsForOldBackupSegments() {
        open()
        tab("History")
        waitFor(hasText("Garden planning"))
        val listMetaPattern = Regex("""\d{4}-\d{2}-\d{2} \d{2}:\d{2} · \d+:\d{2}(?::\d{2})?""")
        val headerRangePattern = Regex("""\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2} – (?:\d{4}-\d{2}-\d{2} )?\d{2}:\d{2}:\d{2}""")
        compose.onAllNodes(hasText("Garden planning")).onFirst().assertExists()
        compose.onAllNodes(SemanticsMatcher("has YYYY-MM-DD HH:mm · MM:SS meta") { node ->
            node.config.getOrElseNullable(androidx.compose.ui.semantics.SemanticsProperties.Text) { null }
                ?.any { listMetaPattern.containsMatchIn(it.text) } == true
        }).onFirst().assertIsDisplayed()

        tap("Garden planning")
        waitFor(hasText("Transcript"))
        // demoBackup의 조각은 start_at이 없어 created_at + round(start * 1000)으로 계산된 HH:mm:ss (+MM:SS)가 보여야 한다.
        val timePattern = Regex("""^\d{2}:\d{2}:\d{2} \(\+\d+:\d{2}(?::\d{2})?\)$""")
        compose.onAllNodes(SemanticsMatcher("has YYYY-MM-DD HH:mm:ss – HH:mm:ss header") { node ->
            node.config.getOrElseNullable(androidx.compose.ui.semantics.SemanticsProperties.Text) { null }
                ?.any { headerRangePattern.containsMatchIn(it.text) } == true
        }).onFirst().assertIsDisplayed()
        compose.onAllNodes(SemanticsMatcher("has segment HH:mm:ss (+MM:SS)") { node ->
            node.config.getOrElseNullable(androidx.compose.ui.semantics.SemanticsProperties.Text) { null }
                ?.any { timePattern.matches(it.text) } == true
        }).onFirst().assertIsDisplayed()
    }

    @Test
    fun buttonSummaryTextFormatsBothLanguages() {
        val en = app.withLanguage("en").resources
        val ko = app.withLanguage("ko").resources
        val defaults = data.settings.value.resetButtonActions()
        assertEquals("Single: Ask · Double: Save conversation", buttonSummaryText(en, defaults))
        assertEquals("1회: 질문하기 · 2회: 대화 저장", buttonSummaryText(ko, defaults))

        val custom = defaults.copy(
            buttonSingleTap = ButtonAction.TOGGLE_RECORDING,
            buttonDoubleTap = ButtonAction.NONE,
        )
        assertEquals("Single: Start/stop recording · Double: None", buttonSummaryText(en, custom))
        assertEquals("1회: 녹음 시작/중단 · 2회: 없음", buttonSummaryText(ko, custom))
    }

    @Test
    fun buttonSettingsCanBeChangedWithoutADeviceAndRestored() {
        val before = data.settings.value
        runBlocking {
            data.updateSettings {
                copy(savedDeviceId = "", savedDeviceName = "").resetButtonActions()
            }
        }
        try {
            open()
            tab("Settings")
            waitFor(hasText("No saved device"))
            waitFor(hasText("Omi button"))
            compose.onNodeWithText("Single: Ask · Double: Save conversation").performScrollTo().assertIsDisplayed()
            compose.onNodeWithText("Omi button").performScrollTo().performClick()

            waitFor(hasText("Press actions"))
            compose.onNodeWithText("Holding the button turns Omi off, so it cannot be remapped.")
                .performScrollTo().assertIsDisplayed()
            compose.onNodeWithText("Restore defaults").performScrollTo().assertIsNotEnabled()

            compose.onNodeWithText("Single press").performScrollTo().performClick()
            waitFor(hasText("Start/stop recording") and hasAnyAncestor(isDialog()))
            compose.onNode(hasText("Start/stop recording") and hasAnyAncestor(isDialog())).performClick()
            compose.waitUntil(5_000) { data.settings.value.buttonSingleTap == ButtonAction.TOGGLE_RECORDING }

            compose.onNodeWithText("Double press").performScrollTo().performClick()
            waitFor(hasText("None") and hasAnyAncestor(isDialog()))
            compose.onNode(hasText("None") and hasAnyAncestor(isDialog())).performClick()
            compose.waitUntil(5_000) { data.settings.value.buttonDoubleTap == ButtonAction.NONE }

            compose.onNodeWithText("Phone microphone").performScrollTo().performClick()
            compose.waitUntil(5_000) { data.settings.value.buttonToggleSource == "phone_mic" }
            compose.onNodeWithText("Android 14/15 blocks starting phone microphone recording from the background.", substring = true)
                .performScrollTo().assertIsDisplayed()

            compose.onNodeWithText("Restore defaults").performScrollTo().assertIsEnabled().performClick()
            compose.waitUntil(5_000) {
                data.settings.value.hasDefaultButtonActions() && data.settings.value.buttonToggleSource == "omi"
            }
            compose.onNodeWithText("Restore defaults").performScrollTo().assertIsNotEnabled()
        } finally {
            runBlocking { data.updateSettings { before } }
        }
    }

    @Test
    fun buttonSettingsCanBeOpenedFromDeviceScreen() {
        DemoDevice.connect("00:11:22:33:44:55", "Omi Demo")
        open()
        waitFor(hasText("Start listening"))
        val deviceSettings = hasText("Device settings")
        if (compose.onAllNodes(deviceSettings).fetchSemanticsNodes().isEmpty()) {
            compose.onAllNodes(hasScrollToNodeAction()).onFirst().performScrollToNode(deviceSettings)
        }
        waitFor(deviceSettings)
        compose.onNode(deviceSettings).performScrollTo().performClick()
        waitFor(hasText("Adjust"))
        compose.onNodeWithText("Omi button").performScrollTo().performClick()
        waitFor(hasText("Press actions"))
        compose.onNodeWithText("Single press").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("Double press").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("Holding the button turns Omi off, so it cannot be remapped.")
            .performScrollTo().assertIsDisplayed()
    }

    @Test
    fun queueInfoSummaryFormatsBothLanguagesAndOverload() {
        val en = app.withLanguage("en").resources
        val ko = app.withLanguage("ko").resources
        val normal = QueueInfo(queued = 0u, running = 1u, pendingAudioMs = 0uL, overloaded = false)
        assertEquals("Queue: waiting 0, running 1", queueInfoSummary(en, normal))
        assertEquals("대기열: 대기 0건, 실행 중 1건", queueInfoSummary(ko, normal))

        val overloaded = QueueInfo(queued = 3u, running = 1u, pendingAudioMs = 125_000uL, overloaded = true)
        assertEquals("Queue overloaded: waiting 3, running 1 (audio 2m 5s)", queueInfoSummary(en, overloaded))
        assertEquals("대기열 과부하: 대기 3건, 실행 중 1건 (오디오 2분 5초)", queueInfoSummary(ko, overloaded))
    }

    @Test
    fun multiServerProfilesAddReorderToggleTestAndDelete() {
        val before = data.settings.value
        val body = """{"name":"mac-mini","version":"0.2.0","protocol":1,"stt":{"model":"whisper","ready":true},"llm":{"model":"qwen","ready":false},"queue":{"queued":2,"running":1,"pending_audio_ms":65000,"overloaded":true}}""".toByteArray()
        val socket = java.net.ServerSocket(0, 8, java.net.InetAddress.getByName("127.0.0.1"))
        val running = java.util.concurrent.atomic.AtomicBoolean(true)
        val serverThread = Thread {
            while (running.get()) {
                try {
                    socket.accept().use { client ->
                        client.soTimeout = 2_000
                        val reader = client.getInputStream().bufferedReader()
                        while (true) {
                            val line = reader.readLine() ?: break
                            if (line.isEmpty()) break
                        }
                        val header = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ${body.size}\r\nConnection: close\r\n\r\n".toByteArray()
                        client.getOutputStream().apply {
                            write(header)
                            write(body)
                            flush()
                        }
                    }
                } catch (_: Exception) {
                    if (!running.get()) break
                }
            }
        }.apply { isDaemon = true; start() }
        val macUrl = "http://127.0.0.1:${socket.localPort}"
        try {
            runBlocking {
                data.updateSettings {
                    copy(stt = Backend.SERVER, llm = Backend.ON_DEVICE, servers = emptyList(), serverUrl = "")
                }
            }
            open()
            tab("Settings")
            waitFor(hasText("On-device models"))
            compose.onAllNodesWithText("Processing").onLast().performClick()
            waitFor(hasText("Add server"))

            compose.onNodeWithText("Add server").performScrollTo().performClick()
            waitFor(hasText("Add own server"))
            compose.onNode(hasSetTextAction() and hasText("Server name (optional)")).performTextInput("Mac mini")
            compose.onNode(hasSetTextAction() and hasText("Server address")).performTextInput(macUrl)
            compose.onNode(hasText("Add server") and hasAnyAncestor(isDialog())).performClick()
            waitFor(hasText("1. Mac mini"))

            // 단일 서버는 바로 펼쳐져 있어 토큰 입력과 연결 시험이 가능하다.
            compose.onNode(hasSetTextAction() and hasText("Server token")).performScrollTo().performTextInput("tok-mac")
            compose.onNodeWithText("Save").performScrollTo().performClick()
            waitFor(hasText("Saved. It is not shown again", substring = true))
            waitFor(hasText("Test connection") and androidx.compose.ui.test.isEnabled())
            compose.onNodeWithText("Test connection").performScrollTo().performSemanticsAction(SemanticsActions.OnClick)
            waitFor(hasText("Connected to mac-mini (0.2.0)"))
            waitFor(hasText("Queue overloaded: waiting 2, running 1 (audio 1m 5s)", substring = true))

            // 2순위 Linux 서버를 추가한 뒤 위로 올려 순서를 바꾼다.
            compose.onNodeWithText("Add server").performScrollTo().performClick()
            waitFor(hasText("Add own server"))
            compose.onNode(hasSetTextAction() and hasText("Server name (optional)") and hasAnyAncestor(isDialog())).performTextInput("Linux")
            compose.onNode(hasSetTextAction() and hasText("Server address") and hasAnyAncestor(isDialog())).performTextInput("https://linux.example:7443")
            compose.onNode(hasText("Add server") and hasAnyAncestor(isDialog())).performClick()
            waitFor(hasText("2. Linux"))

            compose.onAllNodesWithContentDescription("Move up").onLast().performScrollTo().performClick()
            compose.waitUntil(5_000) { data.settings.value.servers.map { it.name } == listOf("Linux", "Mac mini") }
            assertEquals("https://linux.example:7443", data.settings.value.serverUrl)

            // 1순위로 올라간 Linux를 끄면 1순위 활성 서버가 Mac mini로 미러링된다.
            compose.onAllNodesWithText("Use this server").onFirst().performScrollTo().performClick()
            compose.waitUntil(5_000) { data.settings.value.serverUrl == macUrl }

            // Linux 서버 삭제 확인 대화상자.
            compose.onAllNodesWithContentDescription("Delete").onFirst().performScrollTo().performClick()
            waitFor(hasText("Delete Linux?"))
            compose.onNode(hasText("Delete") and hasAnyAncestor(isDialog())).performClick()
            compose.waitUntil(5_000) { data.settings.value.servers.map { it.name } == listOf("Mac mini") }
        } finally {
            running.set(false)
            runCatching { socket.close() }
            serverThread.join(1_000)
            val ids = data.settings.value.servers.map { it.id }
            runBlocking {
                ids.forEach { data.io { setServerToken(it, "") } }
                data.updateSettings { before }
            }
        }
    }

    @Test
    fun fallbackSelectionShowsCloudWarningAndOpensCloudSection() {
        val before = data.settings.value
        runBlocking {
            data.updateSettings {
                copy(
                    stt = Backend.ON_DEVICE,
                    llm = Backend.ON_DEVICE,
                    sttFallbacks = emptyList(),
                    llmFallbacks = emptyList(),
                )
            }
        }
        try {
            open()
            tab("Settings")
            waitFor(hasText("On-device models"))
            compose.onAllNodesWithText("Processing").onLast().performClick()
            waitFor(hasText("Fallback paths"))
            compose.onNodeWithText("Cloud transcription").assertDoesNotExist()

            compose.onAllNodesWithText("Add path").onFirst().performScrollTo().performClick()
            waitFor(hasText("Add fallback path"))
            // 추가 대화상자에 외부 전송·비용 안내가 함께 보인다.
            compose.onNode(hasText("costs may apply", substring = true) and hasAnyAncestor(isDialog())).assertIsDisplayed()
            compose.onNode(hasText("Cloud") and hasAnyAncestor(isDialog())).performClick()
            compose.waitUntil(5_000) { data.settings.value.sttFallbacks == listOf(Backend.CLOUD) }

            waitFor(hasText("1. Cloud"))
            compose.onNodeWithText("Cloud transcription").performScrollTo().assertIsDisplayed()
            compose.onNodeWithText("costs may apply", substring = true).performScrollTo().assertIsDisplayed()

            compose.onAllNodesWithContentDescription("Remove").onFirst().performScrollTo().performClick()
            compose.waitUntil(5_000) { data.settings.value.sttFallbacks.isEmpty() }
            compose.onNodeWithText("Cloud transcription").assertDoesNotExist()
        } finally {
            runBlocking { data.updateSettings { before } }
        }
    }

    @Test
    fun processingScreenSwitchesMultiOnDeviceSttAndSupportsJaZh() {
        val before = data.settings.value
        DemoModels.showOfflineStt = true
        DemoModels.resetStatesForTest()
        runBlocking {
            data.updateSettings {
                copy(stt = Backend.ON_DEVICE, llm = Backend.CLOUD, onDeviceSttModel = "", speechLanguage = "")
            }
        }
        try {
            open()
            tab("Settings")
            waitFor(hasText("On-device models"))
            compose.onAllNodesWithText("Processing").onLast().performClick()

            // 말하는 언어에 일본어(日本語)·중국어(中文)가 포함된다.
            compose.onNodeWithText("Spoken language").performScrollTo().performClick()
            waitFor(hasText("日本語") and hasAnyAncestor(isDialog()))
            compose.onNode(hasText("日本語") and hasAnyAncestor(isDialog())).performClick()
            compose.waitUntil(5_000) { data.settings.value.speechLanguage == "ja" }

            compose.onNodeWithText("Spoken language").performScrollTo().performClick()
            waitFor(hasText("中文") and hasAnyAncestor(isDialog()))
            compose.onNode(hasText("中文") and hasAnyAncestor(isDialog())).performClick()
            compose.waitUntil(5_000) { data.settings.value.speechLanguage == "zh" }

            // 온디바이스 전사 모델에서 TinyASR·Cohere Nano·SenseVoice·Nemotron을 모두 선택할 수 있고 대기 문구는 없다.
            compose.onNodeWithText("Transcription model").performScrollTo().performClick()
            waitFor(hasText("Telegram TinyASR", substring = true) and hasAnyAncestor(isDialog()))
            compose.onNode(hasText("Telegram TinyASR", substring = true) and hasAnyAncestor(isDialog())).performClick()
            compose.waitUntil(5_000) { data.settings.value.onDeviceSttModel == TINYASR_MODEL_ID }
            compose.onNodeWithText("Not included in this build yet", substring = true).assertDoesNotExist()

            // Cohere Nano 선택 시 명시 언어 권장 안내 및 미설치 다운로드 바로가기가 노출된다.
            compose.onNodeWithText("Transcription model").performScrollTo().performClick()
            waitFor(hasText("Cohere Transcribe 2.0 Nano", substring = true) and hasAnyAncestor(isDialog()))
            compose.onNode(hasText("Cohere Transcribe 2.0 Nano", substring = true) and hasAnyAncestor(isDialog())).performClick()
            compose.waitUntil(5_000) { data.settings.value.onDeviceSttModel == COHERE_NANO_MODEL_ID }
            compose.onNodeWithText("Explicit spoken language is recommended", substring = true).performScrollTo().assertIsDisplayed()
            compose.onNodeWithText("Download transcription model (STT)").performScrollTo().assertIsDisplayed()

            // SenseVoice Small 전환 확인.
            compose.onNodeWithText("Transcription model").performScrollTo().performClick()
            waitFor(hasText("SenseVoice Small", substring = true) and hasAnyAncestor(isDialog()))
            compose.onNode(hasText("SenseVoice Small", substring = true) and hasAnyAncestor(isDialog())).performClick()
            compose.waitUntil(5_000) { data.settings.value.onDeviceSttModel == SENSE_VOICE_MODEL_ID }
            compose.onNodeWithText("Fast utterance-level alternative", substring = true).performScrollTo().assertIsDisplayed()
        } finally {
            DemoModels.showOfflineStt = false
            DemoModels.resetStatesForTest()
            runBlocking { data.updateSettings { before } }
        }
    }

    @Test
    fun modelsScreenShowsTinyAsrPacksAuxStatusBundledConfirmAndOfflineSttCards() {
        val before = data.settings.value
        DemoModels.showTinyAsr = true
        DemoModels.showOfflineStt = true
        DemoModels.resetStatesForTest()
        DemoModels.setStateForTest(TINYASR_KO_ID, ModelState.Ready)
        DemoModels.setStateForTest(TINYASR_EN_ID, ModelState.Ready)
        runBlocking {
            data.updateSettings {
                copy(stt = Backend.ON_DEVICE, llm = Backend.CLOUD, onDeviceSttModel = TINYASR_MODEL_ID, speechLanguage = "")
            }
        }
        try {
            open()
            tab("Settings")
            tap("On-device models")

            waitFor(hasText("Telegram TinyASR"))
            compose.onNodeWithText("Selected for transcription").assertIsDisplayed()
            compose.onNodeWithText("TinyASR language packs").performScrollTo().assertIsDisplayed()
            compose.onNodeWithText("TinyASR Korean").performScrollTo().assertIsDisplayed()
            compose.onNodeWithText("TinyASR Japanese").performScrollTo().assertIsDisplayed()
            compose.onNodeWithText("TinyASR Chinese").performScrollTo().assertIsDisplayed()
            compose.onNodeWithText("TinyLID (Language ID)").performScrollTo().assertIsDisplayed()
            compose.onNodeWithText("Silero VAD (TinyASR)").performScrollTo().assertIsDisplayed()

            // Cohere Nano·SenseVoice·Nemotron이 대기 안내 없이 실제 설치·선택 가능한 ModelCard로 표시된다.
            compose.onNodeWithText("Cohere Transcribe 2.0 Nano (int8)").performScrollTo().assertIsDisplayed()
            compose.onNodeWithText("Explicit spoken language is recommended", substring = true).performScrollTo().assertIsDisplayed()
            compose.onNodeWithText("SenseVoice Small (int8)").performScrollTo().assertIsDisplayed()
            compose.onNodeWithText("Nemotron 3.5 ASR Streaming 0.6B").performScrollTo().assertIsDisplayed()
            compose.onNodeWithText("Not included in this build yet", substring = true).assertDoesNotExist()

            // 자동 감지 + 언어팩 2개 이상(ko·en 설치됨) + VAD/LID 없음 → TinyASR 카드 안 첫 미설치 팩(일본어) 확인 창에 보조 파일이 함께 안내된다.
            compose.onNode(
                hasText("Download") and
                    hasAnyAncestor(
                        hasAnySibling(hasText("TinyASR Japanese")),
                    ),
            ).performScrollTo().performClick()
            waitFor(hasText("Also downloads required helper files:", substring = true))
            compose.onNode(hasText("Silero VAD (TinyASR)", substring = true) and hasAnyAncestor(isDialog())).assertIsDisplayed()
            compose.onNode(hasText("TinyLID (Language ID)", substring = true) and hasAnyAncestor(isDialog())).assertIsDisplayed()
            tap("Cancel")

            // VAD와 LID를 설치 완료로 두면 사용 가능 상태가 표시된다.
            DemoModels.setStateForTest(TINYASR_VAD_ID, ModelState.Ready)
            DemoModels.setStateForTest(TINYASR_LID_ID, ModelState.Ready)
            waitFor(hasText("Ready (2 language packs installed)"))
        } finally {
            DemoModels.showTinyAsr = false
            DemoModels.showOfflineStt = false
            DemoModels.resetStatesForTest()
            runBlocking { data.updateSettings { before } }
        }
    }

    @Test
    fun aboutScreenOpensTinyAsrApacheLicenseNotice() {
        open()
        tab("Settings")
        waitFor(hasText("About Weft"))
        compose.onNodeWithText("About Weft").performScrollTo().performClick()
        waitFor(hasText("Licenses and model notices"))
        compose.onNodeWithText("Telegram TinyASR").performScrollTo().performClick()
        waitFor(hasText("Apache License", substring = true) and hasAnyAncestor(isDialog()))
        tap("Close")
    }

    @Test
    fun replacementsScreenAddsEditsValidatesDuplicateAndDeletesRule() {
        val before = data.settings.value
        runBlocking { data.updateSettings { copy(replacements = emptyList()) } }
        try {
            open()
            tab("Settings")
            waitFor(hasText("On-device models"))
            compose.onAllNodesWithText("Processing").onLast().performClick()

            compose.onNodeWithText("Correction dictionary").performScrollTo().performClick()
            waitFor(hasText("No correction rules"))
            compose.onNodeWithText("Applied across every transcription backend", substring = true).assertIsDisplayed()

            // 규칙 추가
            compose.onNodeWithContentDescription("Add rule").performClick()
            waitFor(hasText("Misheard text") and hasAnyAncestor(isDialog()))
            val fields = compose.onAllNodes(hasSetTextAction() and hasAnyAncestor(isDialog()))
            fields[0].performTextInput("리버오미")
            fields[1].performTextInput("LibreOmi")
            compose.onNode(hasText("Save") and hasAnyAncestor(isDialog())).performClick()

            waitFor(hasText("리버오미 → LibreOmi"))
            compose.onNodeWithText("Ignore case").assertIsDisplayed()
            compose.waitUntil(5_000) {
                data.settings.value.replacements == listOf(ReplacementRule("리버오미", "LibreOmi", true))
            }

            // 중복 검증
            compose.onNodeWithContentDescription("Add rule").performClick()
            waitFor(hasText("Misheard text") and hasAnyAncestor(isDialog()))
            val dupFields = compose.onAllNodes(hasSetTextAction() and hasAnyAncestor(isDialog()))
            dupFields[0].performTextInput("리버오미")
            waitFor(hasText("A rule for this text already exists.") and hasAnyAncestor(isDialog()))
            compose.onNode(hasText("Save") and hasAnyAncestor(isDialog())).assertIsNotEnabled()
            compose.onNode(hasText("Cancel") and hasAnyAncestor(isDialog())).performClick()

            // 규칙 편집(대소문자 구분으로 변경)
            compose.onNodeWithContentDescription("Edit").performClick()
            waitFor(hasText("Edit rule") and hasAnyAncestor(isDialog()))
            val editFields = compose.onAllNodes(hasSetTextAction() and hasAnyAncestor(isDialog()))
            editFields[1].performTextReplacement("LibreOmi App")
            compose.onNode(hasText("Ignore case") and hasAnyAncestor(isDialog())).performClick()
            compose.onNode(hasText("Save") and hasAnyAncestor(isDialog())).performClick()

            waitFor(hasText("리버오미 → LibreOmi App"))
            compose.onNodeWithText("Case-sensitive").assertIsDisplayed()
            compose.waitUntil(5_000) {
                data.settings.value.replacements == listOf(ReplacementRule("리버오미", "LibreOmi App", false))
            }

            // 삭제 확인 취소 후 삭제 확정
            compose.onNodeWithContentDescription("Delete").performClick()
            waitFor(hasText("Delete this rule?"))
            compose.onNode(hasText("Cancel") and hasAnyAncestor(isDialog())).performClick()
            compose.onNodeWithText("리버오미 → LibreOmi App").assertIsDisplayed()

            compose.onNodeWithContentDescription("Delete").performClick()
            waitFor(hasText("Delete this rule?"))
            compose.onNode(hasText("Delete") and hasAnyAncestor(isDialog())).performClick()
            waitFor(hasText("No correction rules"))
            compose.waitUntil(5_000) { data.settings.value.replacements.isEmpty() }
        } finally {
            runBlocking { data.updateSettings { before } }
        }
    }

    @Test
    fun conversationScreenAddsRuleTogglesRawAndHandlesSuggestions() {
        val before = data.settings.value
        val core = app.graph.core
        val server = java.net.ServerSocket(0, 8, java.net.InetAddress.getByName("127.0.0.1"))
        val responseBody = """{"choices":[{"message":{"content":"{\"title\":\"주말 모임 준비\",\"summary\":\"도서관 앞 모임 요약\",\"memories\":[],\"tasks\":[],\"topics\":[],\"fragment\":false,\"corrections\":[{\"from\":\"도서관\",\"to\":\"Library\"},{\"from\":\"과일\",\"to\":\"Fruit\"}]}"}}]}"""
            .toByteArray()
        val worker = kotlin.concurrent.thread(isDaemon = true) {
            while (!server.isClosed) {
                try {
                    server.accept().use { socket ->
                        val input = socket.getInputStream()
                        val headerBuf = java.io.ByteArrayOutputStream()
                        while (true) {
                            val b = input.read()
                            if (b < 0) break
                            headerBuf.write(b)
                            val arr = headerBuf.toByteArray()
                            val n = arr.size
                            if (n >= 4 &&
                                arr[n - 4] == '\r'.code.toByte() &&
                                arr[n - 3] == '\n'.code.toByte() &&
                                arr[n - 2] == '\r'.code.toByte() &&
                                arr[n - 1] == '\n'.code.toByte()
                            ) {
                                break
                            }
                        }
                        val headers = headerBuf.toString(Charsets.ISO_8859_1.name())
                        val contentLength = Regex("""(?im)^content-length:\s*(\d+)""")
                            .find(headers)?.groupValues?.get(1)?.toIntOrNull() ?: 0
                        var remaining = contentLength
                        val scratch = ByteArray(1024)
                        while (remaining > 0) {
                            val read = input.read(scratch, 0, minOf(remaining, scratch.size))
                            if (read < 0) break
                            remaining -= read
                        }
                        val out = socket.getOutputStream()
                        out.write(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ${responseBody.size}\r\nConnection: close\r\n\r\n"
                                .toByteArray(),
                        )
                        out.write(responseBody)
                        out.flush()
                    }
                } catch (_: java.io.IOException) {
                    // 서버를 닫는 중이다.
                }
            }
        }
        try {
            runBlocking {
                data.updateSettings {
                    copy(
                        llm = Backend.CLOUD,
                        cloudLlm = CloudLlm.CUSTOM,
                        customLlmUrl = "http://127.0.0.1:${server.localPort}/v1",
                        customLlmModel = "fake",
                        replacements = emptyList(),
                    )
                }
            }
            open()
            tab("History")
            waitFor(hasText("주말 모임 준비"))
            tap("주말 모임 준비")
            waitFor(hasContentDescription("More options"))

            // 요약 재실행으로 실제 코어에 교정 제안 2건을 생성한다.
            compose.onNodeWithContentDescription("More options").performClick()
            tap("Summarize again")
            waitFor(hasText("Summarize again") and hasAnyAncestor(isDialog()))
            compose.onAllNodes(hasText("Summarize again") and hasAnyAncestor(isDialog())).onLast().performClick()

            waitFor(hasText("Suggested corrections"))
            compose.onNodeWithText("도서관 → Library").assertIsDisplayed()
            compose.onNodeWithText("과일 → Fruit").assertIsDisplayed()
            // 자동 등록 금지 확인
            assertTrue(data.settings.value.replacements.isEmpty())

            // 두 번째 제안 무시
            compose.onAllNodesWithText("Dismiss").onLast().performClick()
            compose.waitUntilDoesNotExist(hasText("과일 → Fruit"), 10_000)
            assertEquals(1, runBlocking { data.io { correctionSuggestions("demo-0") } }.size)

            // 첫 번째 제안 추가 → 즉시 재적용 + 설정 반영
            compose.onNodeWithText("Add").performClick()
            compose.waitUntilDoesNotExist(hasText("Suggested corrections"), 10_000)
            waitFor(hasText("이번 주말에 Library 앞에서 만날까요?"))
            compose.waitUntil(5_000) {
                data.settings.value.replacements.any { it.from == "도서관" && it.to == "Library" }
            }

            // 원문 보기 / 교정문 보기 토글
            compose.onNodeWithText("Show original").performScrollTo().performClick()
            waitFor(hasText("이번 주말에 도서관 앞에서 만날까요?"))
            compose.onNodeWithText("Showing original text").assertIsDisplayed()
            compose.onNodeWithText("Show corrected").performScrollTo().performSemanticsAction(SemanticsActions.OnClick)
            waitFor(hasText("이번 주말에 Library 앞에서 만날까요?"))

            // 발화 행에서 교정 사전 추가 (rawText가 미리 채워짐)
            compose.onAllNodesWithContentDescription("Add to dictionary").onFirst().performScrollTo().performClick()
            waitFor(hasText("Add rule") and hasAnyAncestor(isDialog()))
            val fields = compose.onAllNodes(hasSetTextAction() and hasAnyAncestor(isDialog()))
            compose.onNode(hasText("이번 주말에 도서관 앞에서 만날까요?") and hasAnyAncestor(isDialog())).assertExists()
            fields[0].performTextReplacement("ten")
            fields[1].performTextInput("10")
            compose.onNode(hasText("Save") and hasAnyAncestor(isDialog())).performClick()

            waitFor(hasText("Sounds good. Let's meet at 10."))
            waitFor(hasText("Rule saved. Updated segments: 1"))
            compose.waitUntil(5_000) {
                core.conversation("demo-0")?.segments?.any { it.text == "Sounds good. Let's meet at 10." } == true
            }
        } finally {
            server.close()
            worker.join(1_000)
            runBlocking { data.updateSettings { before } }
        }
    }
}
