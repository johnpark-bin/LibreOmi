package org.libreomi.app

import java.io.File
import java.net.HttpURLConnection
import java.net.InetAddress
import java.net.ServerSocket
import java.net.URI
import java.nio.file.Files
import java.util.Collections
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.concurrent.thread
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.libreomi.Backend
import uniffi.libreomi.ButtonAction
import uniffi.libreomi.CancelHandle
import uniffi.libreomi.Core
import uniffi.libreomi.CoreException
import uniffi.libreomi.CorrectionSuggestion
import uniffi.libreomi.Event
import uniffi.libreomi.EventListener
import uniffi.libreomi.FailureKind
import uniffi.libreomi.InferenceFailure
import uniffi.libreomi.LocalLlmReply
import uniffi.libreomi.LocalLlmRequest
import uniffi.libreomi.LogLevel
import uniffi.libreomi.LogSink
import uniffi.libreomi.McpFailure
import uniffi.libreomi.OnDevice
import uniffi.libreomi.PathRuleException
import uniffi.libreomi.PathRuleKind
import uniffi.libreomi.ReplacementRule
import uniffi.libreomi.SecretKey
import uniffi.libreomi.SecretStore
import uniffi.libreomi.ServerProfile
import uniffi.libreomi.Source
import uniffi.libreomi.State
import uniffi.libreomi.SttSinkHandle
import uniffi.libreomi.SttStream
import uniffi.libreomi.VaultFolder
import uniffi.libreomi.defaultPathRule
import uniffi.libreomi.previewPathRule

/** 코어를 JVM에서 불러 픽스처 세션 하나를 끝까지 처리한다. */
class CoreBindingTest {
    private val dir = Files.createTempDirectory("libreomi").toFile()
    private val events = CopyOnWriteArrayList<Event>()
    private val notes = Collections.synchronizedMap(mutableMapOf<String, ByteArray>())
    private val secrets = mutableMapOf<String, String>()
    private var modelReady = true

    private val core = Core.open(
        dir.path,
        object : SecretStore {
            override fun get(key: String) = secrets[key]
            override fun set(key: String, value: String) {
                check(value != "거부") { "keystore" }
                if (value.isEmpty()) secrets.remove(key) else secrets[key] = value
            }
        },
        object : VaultFolder {
            override fun read(path: String) = notes[path]
            override fun write(path: String, bytes: ByteArray) {
                notes[path] = bytes
            }
            override fun delete(path: String) {
                notes.remove(path)
            }
        },
        FakeInference(),
        object : EventListener {
            override fun onEvent(event: Event) {
                events += event
            }
        },
        object : LogSink {
            override fun log(level: LogLevel, message: String) = println("$level $message")
        },
    )

    /** 1초마다 조각 하나를 낸다. */
    private inner class FakeInference : OnDevice {
        override fun openStt(model: String, language: String, sink: SttSinkHandle): SttStream {
            if (!modelReady) throw InferenceFailure.ModelMissing()
            sink.ready()
            return object : SttStream {
                var bytes = 0
                override fun feed(pcm: ByteArray, at: Long): UInt {
                    bytes += pcm.size
                    if (bytes >= 32_000) {
                        bytes = 0
                        sink.segment("조각", at - 900, at)
                    }
                    return 0u
                }
                override fun finish() {
                    thread { sink.finished() }
                }
                override fun abort() = Unit
            }
        }

        override fun complete(model: String, request: LocalLlmRequest, cancel: CancelHandle) =
            LocalLlmReply("""{"title":"픽스처","summary":"요약","memories":[],"tasks":[]}""")

        override fun maxInputChars(model: String) = 8_000u
        override fun hasLlm(model: String) = true
    }

    @After
    fun close() {
        core.shutdown()
        core.close()
        dir.deleteRecursively()
    }

    private fun waitFor(what: String, done: () -> Boolean) {
        val until = System.nanoTime() + 5_000_000_000
        while (!done()) {
            assertTrue(what, System.nanoTime() < until)
            Thread.sleep(5)
        }
    }

    @Test
    fun `픽스처 세션이 요약된 대화와 노트가 된다`() {
        core.saveSettings(core.settings().copy(vaultFolder = "test", llm = Backend.ON_DEVICE, dailyNotes = false))
        core.start(Source.OMI, 20u)
        waitFor("listening") { core.session().state == State.LISTENING }
        val fixture = File(System.getProperty("libreomi.fixtures")!!, "opus_tone.jsonl")
        val packet = Regex(""""ch":"audio","b":"([^"]+)"""")
        val packets = fixture.readLines().mapNotNull { packet.find(it)?.groupValues?.get(1) }
        assertTrue(packets.size > 100)
        packets.forEach { core.onAudioPacket(java.util.Base64.getDecoder().decode(it)) }
        waitFor("segment") { core.session().segments.isNotEmpty() }
        core.stop()
        waitFor("saved") { core.conversations("", 10u, 0u).any { it.title == "픽스처" } }
        waitFor("jobs") { core.jobs().isEmpty() }

        val id = core.conversations("픽스처", 10u, 0u).single().id
        assertEquals("조각", core.conversation(id)!!.segments.first().text)
        assertTrue(notes.keys.single().endsWith("픽스처.md"))
        assertEquals(0uL, core.session().packetGaps)
        val progress = core.queueProgress()
        assertEquals(0u, progress.active)
        assertEquals(0u, progress.queued)
        assertEquals(0u, progress.held)
        assertNull(progress.progress)
        assertNull(progress.etaMs)

        assertEquals(0.toUByte(), core.settings().tinyasrThreads)
        core.saveSettings(core.settings().copy(tinyasrThreads = 4.toUByte()))
        assertEquals(4.toUByte(), core.settings().tinyasrThreads)
        core.saveSettings(core.settings().copy(tinyasrThreads = 20.toUByte()))
        assertEquals(8.toUByte(), core.settings().tinyasrThreads)

        // 날짜 노트를 켜면 있던 대화로 만든다.
        core.saveSettings(core.settings().copy(dailyNotes = true))
        waitFor("daily") { core.jobs().isEmpty() }
        val daily = notes.entries.single { it.key.startsWith("Daily/") }
        assertTrue(daily.value.decodeToString().contains("|픽스처]]"))
    }

    @Test
    fun `경로 틀의 예시와 이유가 넘어온다`() {
        val kind = PathRuleKind.CONVERSATION
        assertEquals("노트/회의.md", previewPathRule(kind, "노트/{title}", "회의"))
        assertEquals(previewPathRule(kind, "", "회의"), previewPathRule(kind, defaultPathRule(kind), "회의"))
        val error = assertThrows(PathRuleException.UnknownToken::class.java) { previewPathRule(kind, "{hour}", "") }
        assertEquals("{hour}", error.token)
        val bad = core.settings().copy(dailyPathRule = "{year}")
        val refused = assertThrows(CoreException.Backend::class.java) { core.saveSettings(bad) }
        assertEquals(FailureKind.PERMANENT, refused.kind)
        assertEquals("", core.settings().dailyPathRule)
    }

    @Test
    fun `MCP를 켜고 끄고 토큰을 다룬다`() {
        assertFalse(core.settings().mcpEnabled)
        for (address in listOf("192.168.0.2", "0.0.0.0", "pixel.ts.net", "")) {
            assertThrows(McpFailure.NotTailnet::class.java) { core.mcpStart(address) }
        }
        // 이 기계의 주소가 아닌 tailnet 주소.
        assertThrows(McpFailure.AddressUnavailable::class.java) { core.mcpStart("100.127.255.254") }
        ServerSocket(7444, 1, InetAddress.getByName("127.0.0.1")).use {
            assertThrows(McpFailure.PortInUse::class.java) { core.mcpStart("127.0.0.1") }
        }
        assertNull(core.mcpStatus().url)
        assertFalse(core.mcpStatus().hasToken)

        core.mcpStart("127.0.0.1")
        val token = core.mcpIssueToken()
        val status = core.mcpStatus()
        assertEquals("http://127.0.0.1:7444/mcp", status.url)
        assertTrue(status.hasToken)
        assertFalse(secrets.values.any { token in it })
        fun answer(): Int {
            val connection = URI(status.url!!).toURL().openConnection() as HttpURLConnection
            connection.setRequestProperty("Authorization", "Bearer $token")
            return connection.responseCode
        }
        // 토큰은 맞고 GET이라서 거절된다.
        assertEquals(405, answer())
        core.mcpRevokeToken()
        assertEquals(401, answer())
        assertFalse(core.mcpStatus().hasToken)
        core.mcpStop()
        assertNull(core.mcpStatus().url)
        assertThrows(java.net.ConnectException::class.java) { answer() }
    }

    @Test
    fun `오류가 종류를 지닌 채 넘어온다`() {
        assertThrows(CoreException.UnsupportedCodec::class.java) { core.start(Source.OMI, null) }
        assertThrows(CoreException.BadBackup::class.java) {
            core.importBackup("{}", uniffi.libreomi.ImportMode.MERGE)
        }
        // 플랫폼이 던진 예상 밖의 예외도 죽지 않고 돌아온다.
        assertThrows(CoreException.Secret::class.java) { core.setSecret(SecretKey.GEMINI, "거부") }
        core.setSecret(SecretKey.GEMINI, " key ")
        assertEquals("key", secrets["gemini"])
        assertTrue(core.hasSecret(SecretKey.GEMINI))

        modelReady = false
        core.start(Source.PHONE_MIC, null)
        waitFor("start failed") { events.any { it is Event.StartFailed } }
        assertEquals(State.IDLE, core.session().state)
    }

    @Test
    fun `버튼 동작 매핑과 토글 이벤트가 바인딩을 넘는다`() {
        val defaults = core.settings()
        assertEquals(ButtonAction.ASK, defaults.buttonSingleTap)
        assertEquals(ButtonAction.SAVE_CONVERSATION, defaults.buttonDoubleTap)

        val updated = defaults.copy(
            buttonSingleTap = ButtonAction.TOGGLE_RECORDING,
            buttonDoubleTap = ButtonAction.NONE,
        )
        core.saveSettings(updated)
        val loaded = core.settings()
        assertEquals(ButtonAction.TOGGLE_RECORDING, loaded.buttonSingleTap)
        assertEquals(ButtonAction.NONE, loaded.buttonDoubleTap)

        events.clear()
        core.onButton(byteArrayOf(1, 0, 0, 0))
        waitFor("toggle requested") { events.contains(Event.ToggleRecordingRequested) }
    }

    @Test
    fun `다중 서버 프로파일과 토큰 및 개별 연결 시험이 바인딩을 넘는다`() {
        val server = com.sun.net.httpserver.HttpServer.create(java.net.InetSocketAddress("127.0.0.1", 0), 0)
        server.createContext("/v1/info") { ex ->
            val body = """{"name":"mac-mini","version":"0.2.0","protocol":1,"stt":{"model":"m","ready":true},"llm":{"model":"l","ready":false},"queue":{"queued":2,"running":1,"pending_audio_ms":42000,"overloaded":true}}""".toByteArray()
            ex.sendResponseHeaders(200, body.size.toLong())
            ex.responseBody.use { it.write(body) }
        }
        server.start()
        try {
            val url = "http://127.0.0.1:${server.address.port}"
            // 구 server_token 이행 확인.
            secrets["server_token"] = "legacy-tok"
            val migrated = core.settings().copy(
                stt = Backend.SERVER,
                serverUrl = url,
            )
            core.saveSettings(migrated)
            val loaded = core.settings()
            assertEquals("default", loaded.servers.single().id)
            assertTrue(core.hasServerToken("default"))
            assertEquals("legacy-tok", secrets["server_token:default"])

            // 새 프로파일 추가 + fallback 저장 + 서버별 토큰 + 단독 연결 시험(queue 포함).
            val profiles = listOf(
                ServerProfile(id = "default", name = "Mac", url = "http://127.0.0.1:9", enabled = true),
                ServerProfile(id = "linux-1", name = "Linux", url = url, enabled = false),
            )
            core.saveSettings(
                loaded.copy(
                    servers = profiles,
                    sttFallbacks = listOf(Backend.SERVER, Backend.CLOUD, Backend.CLOUD),
                    llmFallbacks = listOf(Backend.SERVER),
                ),
            )
            val after = core.settings()
            assertEquals(listOf("default", "linux-1"), after.servers.map { it.id })
            assertEquals(listOf(Backend.CLOUD), after.sttFallbacks)
            assertEquals(listOf(Backend.SERVER), after.llmFallbacks)
            assertFalse(core.hasServerToken("linux-1"))
            core.setServerToken("linux-1", " tok-2 ")
            assertTrue(core.hasServerToken("linux-1"))
            assertEquals("tok-2", secrets["server_token:linux-1"])

            val info = core.testServerProfile("linux-1")
            assertEquals("mac-mini", info.name)
            assertEquals(true, info.stt.ready)
            assertEquals(false, info.llm.ready)
            assertEquals(2u, info.queue!!.queued)
            assertEquals(1u, info.queue!!.running)
            assertEquals(42_000uL, info.queue!!.pendingAudioMs)
            assertTrue(info.queue!!.overloaded)

            core.setServerToken("linux-1", "")
            assertFalse(core.hasServerToken("linux-1"))
        } finally {
            server.stop(0)
        }
    }

    @Test
    fun `전사 교정 규칙과 제안 수락 무시가 바인딩을 왕복한다`() {
        val server = com.sun.net.httpserver.HttpServer.create(java.net.InetSocketAddress("127.0.0.1", 0), 0)
        server.createContext("/v1/chat/completions") { ex ->
            val body = """{"choices":[{"message":{"content":"{\"title\":\"교정\",\"summary\":\"요약\",\"memories\":[],\"tasks\":[],\"topics\":[],\"fragment\":false,\"corrections\":[{\"from\":\"조각\",\"to\":\"Piece\"},{\"from\":\"버릴것\",\"to\":\"Drop\"}]}"}}]}""".toByteArray()
            ex.sendResponseHeaders(200, body.size.toLong())
            ex.responseBody.use { it.write(body) }
        }
        server.start()
        try {
            val url = "http://127.0.0.1:${server.address.port}/v1"
            core.saveSettings(
                core.settings().copy(
                    llm = Backend.CLOUD,
                    cloudLlm = uniffi.libreomi.CloudLlm.CUSTOM,
                    customLlmUrl = url,
                    customLlmModel = "fake",
                    replacements = listOf(ReplacementRule(from = " 조각 ", to = " Chunk ", ignoreCase = true)),
                ),
            )
            assertEquals(
                listOf(ReplacementRule(from = "조각", to = "Chunk", ignoreCase = true)),
                core.settings().replacements,
            )

            // 규칙 없이 세션을 먼저 녹음하고 저장한 뒤 재적용·제안 왕복을 본다.
            core.saveSettings(core.settings().copy(replacements = emptyList()))
            core.start(Source.PHONE_MIC, null)
            waitFor("listening") { core.session().state == State.LISTENING }
            core.onMicPcm(ByteArray(32_000))
            waitFor("segment") { core.session().segments.isNotEmpty() }
            core.stop()
            waitFor("saved") { core.conversations("교정", 10u, 0u).isNotEmpty() }
            val id = core.conversations("교정", 10u, 0u).single().id
            waitFor("suggestions") { core.correctionSuggestions(id).size == 2 }
            assertEquals(
                listOf(
                    CorrectionSuggestion(from = "조각", to = "Piece"),
                    CorrectionSuggestion(from = "버릴것", to = "Drop"),
                ),
                core.correctionSuggestions(id),
            )

            core.dismissCorrectionSuggestion(id, "버릴것")
            assertEquals(listOf(CorrectionSuggestion(from = "조각", to = "Piece")), core.correctionSuggestions(id))

            val accepted = core.acceptCorrectionSuggestion(id, "조각", "Piece")
            assertEquals(1u, accepted)
            assertTrue(core.correctionSuggestions(id).isEmpty())
            val seg = core.conversation(id)!!.segments.first()
            assertEquals("Piece", seg.text)
            assertEquals("조각", seg.rawText)

            core.saveSettings(core.settings().copy(replacements = listOf(ReplacementRule("Piece", "Part", true))))
            assertEquals(1u, core.applyReplacementsToConversation(id))
            val seg2 = core.conversation(id)!!.segments.first()
            assertEquals("Part", seg2.text)
            assertEquals("조각", seg2.rawText)
        } finally {
            server.stop(0)
        }
    }
}
