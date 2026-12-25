package org.libreomi.app.ui

import android.Manifest
import android.app.ActivityManager
import android.app.NotificationManager
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.res.Configuration
import android.os.Build
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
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
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.libreomi.app.App
import org.libreomi.app.demo.DemoActivity
import org.libreomi.app.demo.DemoDevice
import org.libreomi.app.demo.DemoSession
import org.libreomi.app.demo.demoBackup
import org.libreomi.app.platform.McpService
import uniffi.libreomi.Backend
import uniffi.libreomi.ImportMode
import uniffi.libreomi.SdPending
import uniffi.libreomi.SecretKey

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

    private fun open() {
        scenario = ActivityScenario.launch(Intent(app, DemoActivity::class.java))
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

    @Test
    fun recordingWithADeviceShowsSegmentsAndStops() {
        open()
        tap("Find device")
        tap("Connect")
        waitFor(hasText("Connected"))
        tap("Start listening")
        waitFor(hasText("Sounds good. Let's meet at ten in the morning."))
        tap("Stop listening")
        // 사용자가 끄면 일시 중지라 시작 버튼이 다시 켜는 버튼이 된다(FD-2).
        waitFor(hasText("Turn on recording"))
        compose.onNodeWithText("Disconnect").performClick()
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
        org.junit.Assume.assumeFalse("이미 넣은 키를 덮어쓰지 않는다", before)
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
    }
}
