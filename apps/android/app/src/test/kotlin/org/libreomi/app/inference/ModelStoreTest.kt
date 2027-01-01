package org.libreomi.app.inference

import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.net.ServerSocket
import java.net.Socket
import java.nio.file.Files
import java.security.MessageDigest
import java.security.cert.CertPathBuilderException
import java.security.cert.CertPathValidatorException
import java.security.cert.CertificateException
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.atomic.AtomicInteger
import java.util.zip.GZIPOutputStream
import javax.net.ssl.SSLHandshakeException
import javax.net.ssl.SSLServerSocket
import kotlin.concurrent.thread
import kotlin.random.Random
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.apache.commons.compress.archivers.tar.TarArchiveEntry
import org.apache.commons.compress.archivers.tar.TarArchiveOutputStream
import org.apache.commons.compress.archivers.tar.TarConstants
import org.apache.commons.compress.compressors.bzip2.BZip2CompressorOutputStream
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.libreomi.app.R
import org.libreomi.app.ui.text

class ModelStoreTest {
    private val base = Files.createTempDirectory("models").toFile()
    private val root = base.resolve("models")
    private val server = Server()
    private var free = Long.MAX_VALUE / 2
    private val content = Random(1).nextBytes(3_000_000)
    private val weights = Random(2).nextBytes(200_000)

    @After
    fun close() {
        server.close()
        base.deleteRecursively()
    }

    private fun sha(bytes: ByteArray) = MessageDigest.getInstance("SHA-256").digest(bytes).toHex()

    private fun plain(bytes: Long = content.size.toLong(), sha256: String = sha(content)) =
        RemoteFile("${server.url}/m.bin", bytes, sha256)

    private fun model(vararg files: RemoteFile) =
        CatalogModel("m", ModelKind.LLM, "M", true, files.toList(), 0)

    private fun store(model: CatalogModel) = ModelStore(root, listOf(model), { free }, retryDelayMs = 1, readTimeoutMs = 1_000)
    private fun installed(name: String) = root.resolve("m/$name")
    private fun leftovers() = root.resolve(".tmp/m").walk().filter { it.isFile }.toList()

    /** 항목 이름과 내용을 담은 tar.bz2. 내용이 없으면 `/etc/passwd`를 가리키는 링크다. */
    private fun archive(vararg entries: Pair<String, ByteArray?>): ByteArray {
        val out = ByteArrayOutputStream()
        TarArchiveOutputStream(BZip2CompressorOutputStream(out)).use { tar ->
            for ((name, bytes) in entries) {
                val entry = if (bytes == null) {
                    TarArchiveEntry(name, TarConstants.LF_SYMLINK).apply { linkName = "/etc/passwd" }
                } else {
                    TarArchiveEntry(name, true).apply { size = bytes.size.toLong() }
                }
                tar.putArchiveEntry(entry)
                bytes?.let(tar::write)
                tar.closeArchiveEntry()
            }
        }
        return out.toByteArray()
    }

    private fun packed(archive: ByteArray, wanted: String = "top/w.onnx"): CatalogModel {
        server.files["/a.tar.bz2"] = archive
        return model(
            RemoteFile("${server.url}/a.tar.bz2", archive.size.toLong(), sha(archive), mapOf(wanted to weights.size.toLong())),
        )
    }

    @Test
    fun `끊기면 받은 곳부터 잇는다`() = runBlocking {
        server.files["/m.bin"] = content
        server.cutAfter = 1_000_000
        val store = store(model(plain()))
        assertEquals(ModelState.Ready, store.install("m"))
        assertArrayEquals(content, installed("m.bin").readBytes())
        assertEquals(listOf(null, "bytes=1000000-", "bytes=2000000-"), server.ranges.toList())
        assertTrue(leftovers().isEmpty())
    }

    @Test
    fun `범위를 모르는 서버면 처음부터 받는다`() = runBlocking {
        server.files["/m.bin"] = content
        server.ignoreRange = true
        root.resolve(".tmp/m").mkdirs()
        root.resolve(".tmp/m/0.part").writeBytes(ByteArray(500))
        assertEquals(ModelState.Ready, store(model(plain())).install("m"))
        assertArrayEquals(content, installed("m.bin").readBytes())
    }

    @Test
    fun `엉뚱한 답이 받아 둔 것을 덮지 않는다`() = runBlocking {
        server.files["/m.bin"] = "<html>로그인</html>".toByteArray()
        server.ignoreRange = true
        root.resolve(".tmp/m").mkdirs()
        val part = root.resolve(".tmp/m/0.part").apply { writeBytes(content.copyOf(1_000)) }
        assertEquals(ModelState.Failed(ModelFailure.NETWORK), store(model(plain())).install("m"))
        assertEquals(1_000, part.length())
    }

    @Test
    fun `해시가 다르면 설치하지 않고 받은 것을 버린다`() = runBlocking {
        server.files["/m.bin"] = content
        val store = store(model(plain(sha256 = sha(weights))))
        assertEquals(ModelState.Failed(ModelFailure.CORRUPT), store.install("m"))
        assertFalse(root.resolve("m").exists())
        assertTrue(leftovers().isEmpty())
    }

    @Test
    fun `자리가 모자라면 요청하지 않는다`() = runBlocking {
        server.files["/m.bin"] = content
        free = 1_000_000_000 + content.size - 1L
        val store = store(model(plain()))
        assertEquals(ModelState.Failed(ModelFailure.NO_SPACE), store.install("m"))
        assertTrue(server.ranges.isEmpty())
        // 이미 받은 만큼은 더 필요하지 않다.
        root.resolve(".tmp/m/0.part").writeBytes(content.copyOf(10))
        assertEquals(ModelState.Ready, store.install("m"))
    }

    @Test
    fun `없는 파일은 다시 시도하지 않는다`() = runBlocking {
        assertEquals(ModelState.Failed(ModelFailure.NETWORK), store(model(plain())).install("m"))
        assertEquals(1, server.ranges.size)
    }

    @Test
    fun `멈춘 서버에서도 취소되고 다음에 잇는다`() = runBlocking {
        server.files["/m.bin"] = content
        server.stallAfter = 2_000_000
        val store = store(model(plain()))
        val job = launch(Dispatchers.Default) { store.install("m") }
        withTimeout(5_000) { while (root.resolve(".tmp/m/0.part").length() < 2_000_000) delay(5) }
        assertTrue((store.state("m") as ModelState.Downloading).received >= 1_000_000)
        withTimeout(2_000) { job.cancelAndJoin() }

        // 새 프로세스가 이어받는다.
        server.stallAfter = null
        val next = store(model(plain()))
        assertEquals(ModelState.Missing, next.state("m"))
        next.restore(setOf("m"))
        assertEquals(ModelState.Downloading(2_000_000, content.size.toLong()), next.state("m"))
        assertEquals(ModelState.Ready, next.install("m"))
        assertEquals("bytes=2000000-", server.ranges.last())
    }

    @Test
    fun `버리면 받던 것을 지우고 설치된 모델은 남긴다`() = runBlocking {
        server.files["/m.bin"] = content
        val store = store(model(plain()))
        root.resolve(".tmp/m").mkdirs()
        root.resolve(".tmp/m/0.part").writeBytes(ByteArray(10))
        store.discard("m")
        assertTrue(leftovers().isEmpty())
        assertEquals(ModelState.Missing, store.state("m"))

        store.install("m")
        store.discard("m")
        assertEquals(ModelState.Ready, store.state("m"))
        assertEquals(ModelState.Ready, store(model(plain())).state("m"))
        store.delete("m")
        assertEquals(ModelState.Missing, store.state("m"))
        assertFalse(root.resolve("m").exists())
    }

    @Test
    fun `설치하다 꺼지면 받은 것으로 마저 설치한다`() = runBlocking {
        val model = packed(archive("top/w.onnx" to weights))
        root.resolve(".tmp/m/out").mkdirs()
        root.resolve(".tmp/m/0.part").writeBytes(server.files.getValue("/a.tar.bz2"))
        root.resolve(".tmp/m/out/w.onnx").writeBytes(ByteArray(7))
        val store = store(model)
        assertEquals(ModelState.Missing, store.state("m"))
        assertEquals(ModelState.Ready, store.install("m"))
        assertArrayEquals(weights, installed("w.onnx").readBytes())
        assertTrue(server.ranges.isEmpty())
    }

    @Test
    fun `오래 버려진 내려받기는 지우고 새것은 둔다`() = runBlocking {
        val temp = root.resolve(".tmp/m").apply { mkdirs() }
        val part = temp.resolve("0.part").apply { writeBytes(ByteArray(10)) }
        val store = store(model(plain()))
        store.restore(emptySet())
        assertTrue(part.exists())
        temp.walkBottomUp().forEach { it.setLastModified(1_000) }
        store.restore(emptySet())
        assertFalse(temp.exists())
    }

    @Test
    fun `목록에서 빠진 모델의 폴더를 찾아 지운다`() = runBlocking {
        for (path in listOf("old/a.bin", "old/cache/b.bin", "m/m.bin", ".tmp/old/0.part", ".tmp/m/0.part")) {
            root.resolve(path).apply { parentFile!!.mkdirs() }.writeBytes(ByteArray(10))
        }
        val store = store(model(plain()))
        store.restore(emptySet())
        assertEquals(mapOf("old" to 20L), store.orphans.value)
        assertFalse(root.resolve(".tmp/old").exists())
        assertTrue(root.resolve(".tmp/m/0.part").exists())
        store.delete("old")
        assertTrue(store.orphans.value.isEmpty())
        assertFalse(root.resolve("old").exists())
        assertTrue(root.resolve("m/m.bin").exists())
    }

    @Test
    fun `아무것도 받은 적 없는 앱도 켜진다`() = runBlocking {
        val store = store(model(plain()))
        store.restore(emptySet())
        assertEquals(ModelState.Missing, store.state("m"))
    }

    @Test
    fun `필요한 항목만 꺼낸다`() = runBlocking {
        val model = packed(archive("top/README.md" to ByteArray(9), "top/w.onnx" to weights, "top/x.wav" to ByteArray(9)))
        assertEquals(ModelState.Ready, store(model).install("m"))
        assertEquals(listOf("w.onnx"), root.resolve("m").list()!!.toList())
    }

    @Test
    fun `폴더를 벗어나거나 링크인 항목이 있으면 거부한다`() = runBlocking {
        val cases = listOf(
            archive("../../evil" to weights, "top/w.onnx" to weights),
            archive("/evil" to weights, "top/w.onnx" to weights),
            archive("top/w.onnx" to null),
            archive("top/w.onnx" to weights.copyOf(5)),
            archive("other/w.onnx" to weights),
            content,
        )
        for ((i, bytes) in cases.withIndex()) {
            assertEquals("$i", ModelState.Failed(ModelFailure.CORRUPT), store(packed(bytes)).install("m"))
            assertFalse(root.resolve("m").exists())
        }
        // 목록이 잘못 적혀도 압축 파일 밖에 쓰지 않는다.
        val listed = packed(archive("../w.onnx" to weights), wanted = "../w.onnx")
        assertEquals(ModelState.Failed(ModelFailure.CORRUPT), store(listed).install("m"))
        assertEquals(listOf("models"), base.list()!!.toList())
    }

    private fun gzip(bytes: ByteArray): ByteArray {
        val out = ByteArrayOutputStream()
        GZIPOutputStream(out).use { it.write(bytes) }
        return out.toByteArray()
    }

    private fun gzipped(
        archive: ByteArray,
        targetName: String = "ko.tzf",
        unpackedBytes: Long = weights.size.toLong(),
        sha256: String = sha(archive),
    ): CatalogModel {
        server.files["/ko.tzf.gz"] = archive
        return model(
            RemoteFile("${server.url}/ko.tzf.gz", archive.size.toLong(), sha256, mapOf(targetName to unpackedBytes)),
        )
    }

    @Test
    fun `단일 gz 파일을 검증해 원자적으로 푼다`() = runBlocking {
        val packed = gzip(weights)
        val model = gzipped(packed)
        assertEquals(ModelState.Ready, store(model).install("m"))
        assertArrayEquals(weights, installed("ko.tzf").readBytes())
        assertTrue(leftovers().isEmpty())
        assertEquals(listOf("ko.tzf"), root.resolve("m").list()!!.toList())
    }

    @Test
    fun `gz 해시 불일치와 손상·경로 이탈·크기 불일치를 거부한다`() = runBlocking {
        val packed = gzip(weights)
        // 해시 불일치
        assertEquals(
            ModelState.Failed(ModelFailure.CORRUPT),
            store(gzipped(packed, sha256 = sha(weights))).install("m"),
        )
        assertFalse(root.resolve("m").exists())

        // 손상된 gzip 바이트
        assertEquals(ModelState.Failed(ModelFailure.CORRUPT), store(gzipped(weights)).install("m"))
        assertFalse(root.resolve("m").exists())

        // 크기 불일치(실제보다 작음 / 큼)
        for (wrongSize in listOf(weights.size - 1L, weights.size + 1L)) {
            assertEquals(
                ModelState.Failed(ModelFailure.CORRUPT),
                store(gzipped(packed, unpackedBytes = wrongSize)).install("m"),
            )
            assertFalse(root.resolve("m").exists())
        }

        // 경로 이탈 시도
        for (badName in listOf("../evil", "/etc/passwd", "sub/file.tzf", "..")) {
            assertEquals(
                ModelState.Failed(ModelFailure.CORRUPT),
                store(gzipped(packed, targetName = badName)).install("m"),
            )
            assertFalse(root.resolve("m").exists())
        }
        assertEquals(listOf("models"), base.list()!!.toList())
    }

    @Test
    fun `신규 오프라인 STT 카탈로그는 커밋 고정 URL과 유효한 SHA-256 및 메타데이터를 갖는다`() {
        val hex64 = Regex("^[0-9a-f]{64}$")
        val hfPinned = Regex("^https://huggingface\\.co/[^/]+/[^/]+/resolve/[0-9a-f]{40}/[^/]+$")

        val nemotron = CATALOG.first { it.id == NEMOTRON_MODEL_ID }
        assertEquals(ModelKind.STT, nemotron.kind)
        assertEquals(SttEngine.ONLINE_NEMOTRON, nemotron.sttEngine)
        assertFalse(nemotron.requiresExplicitLanguage)

        val cohere = CATALOG.first { it.id == COHERE_NANO_MODEL_ID }
        assertEquals(ModelKind.STT, cohere.kind)
        assertEquals(SttEngine.OFFLINE_COHERE, cohere.sttEngine)
        assertTrue(cohere.requiresExplicitLanguage)
        assertEquals(6, cohere.files.size)
        assertEquals(555_938_197L, cohere.downloadBytes)
        assertEquals(
            setOf("encoder.onnx", "encoder.onnx.data", "decoder.onnx", "decoder.onnx.data", "tokens.txt", "silero_vad.onnx"),
            cohere.installs.keys,
        )
        assertEquals(VAD, cohere.files.last())
        for (file in cohere.files.dropLast(1)) {
            assertTrue(file.url, hfPinned.matches(file.url))
            assertFalse(file.url.contains("/resolve/main/"))
            assertTrue(file.sha256, hex64.matches(file.sha256))
            assertTrue(file.bytes > 0L)
        }
        assertTrue(cohere.memoryBytes > cohere.downloadBytes)

        val senseVoice = CATALOG.first { it.id == SENSE_VOICE_MODEL_ID }
        assertEquals(ModelKind.STT, senseVoice.kind)
        assertEquals(SttEngine.OFFLINE_SENSE_VOICE, senseVoice.sttEngine)
        assertFalse(senseVoice.requiresExplicitLanguage)
        assertEquals(3, senseVoice.files.size)
        assertEquals(240_193_589L, senseVoice.downloadBytes)
        assertEquals(
            setOf("model.int8.onnx", "tokens.txt", "silero_vad.onnx"),
            senseVoice.installs.keys,
        )
        assertEquals(VAD, senseVoice.files.last())
        for (file in senseVoice.files.dropLast(1)) {
            assertTrue(file.url, hfPinned.matches(file.url))
            assertFalse(file.url.contains("/resolve/main/"))
            assertTrue(file.sha256, hex64.matches(file.sha256))
            assertTrue(file.bytes > 0L)
        }
        assertTrue(senseVoice.memoryBytes > senseVoice.downloadBytes)

        // 기존 카탈로그와 ID·파일 무회귀 및 신규 6대 STT/공용 화자 구분 카탈로그 검증
        val catalogIds = CATALOG.map { it.id }
        assertEquals(catalogIds.size, catalogIds.toSet().size)
        assertEquals(
            listOf(
                NEMOTRON_MODEL_ID,
                COHERE_NANO_MODEL_ID,
                SENSE_VOICE_MODEL_ID,
                "gemma-4-e2b",
                "gemma-4-e4b",
                QWEN3_ASR_06B_MODEL_ID,
                WHISPER_SMALL_MODEL_ID,
                WHISPER_TURBO_MODEL_ID,
                NEMOTRON_160MS_MODEL_ID,
                NEMOTRON_320MS_MODEL_ID,
                NEMOTRON_1120MS_MODEL_ID,
                GEMMA_4_E2B_GGUF_MODEL_ID,
                QWEN_3_5_2B_GGUF_MODEL_ID,
                QWEN_3_5_4B_GGUF_MODEL_ID,
                HY_MT3_1_8B_GGUF_MODEL_ID,
            ),
            catalogIds,
        )
        assertEquals(40, TINYASR_CATALOG.size)
        assertEquals(
            listOf(DIARIZATION_PYANNOTE_ID, DIARIZATION_CAMPPLUS_ID, DIARIZATION_TITANET_ID),
            DIARIZATION_CATALOG.map { it.id },
        )
        assertEquals(
            (CATALOG + TINYASR_CATALOG + DIARIZATION_CATALOG).map { it.id },
            DOWNLOAD_CATALOG.map { it.id },
        )
        assertEquals(DOWNLOAD_CATALOG.size, DOWNLOAD_CATALOG.map { it.id }.toSet().size)
        for (model in listOf(cohere, senseVoice)) {
            assertEquals(model.files.size, model.installs.size)
            assertTrue(model.files.all { it.bytes > 0L && hex64.matches(it.sha256) })
            assertFalse(isTinyAsrModelId(model.id))
        }

        val qwen = CATALOG.first { it.id == QWEN3_ASR_06B_MODEL_ID }
        assertEquals(SttEngine.OFFLINE_QWEN3_ASR, qwen.sttEngine)
        assertTrue(qwen.highMemoryWarning)
        assertEquals(1_900_000_000L, qwen.memoryBytes)
        assertEquals(
            setOf(
                "conv_frontend.onnx",
                "encoder.int8.onnx",
                "decoder.int8.onnx",
                "tokenizer/vocab.json",
                "tokenizer/merges.txt",
                "tokenizer/tokenizer_config.json",
                "silero_vad.onnx",
            ),
            qwen.installs.keys,
        )
        assertEquals(VAD, qwen.files.last())

        val whisperSmall = CATALOG.first { it.id == WHISPER_SMALL_MODEL_ID }
        assertEquals(SttEngine.OFFLINE_WHISPER, whisperSmall.sttEngine)
        assertFalse(whisperSmall.highMemoryWarning)
        assertEquals(
            setOf("small-encoder.int8.onnx", "small-decoder.int8.onnx", "small-tokens.txt", "silero_vad.onnx"),
            whisperSmall.installs.keys,
        )

        val whisperTurbo = CATALOG.first { it.id == WHISPER_TURBO_MODEL_ID }
        assertEquals(SttEngine.OFFLINE_WHISPER, whisperTurbo.sttEngine)
        assertTrue(whisperTurbo.highMemoryWarning)
        assertEquals(1_700_000_000L, whisperTurbo.memoryBytes)
        assertEquals(
            setOf("turbo-encoder.int8.onnx", "turbo-decoder.int8.onnx", "turbo-tokens.txt", "silero_vad.onnx"),
            whisperTurbo.installs.keys,
        )

        val nemotron160 = CATALOG.first { it.id == NEMOTRON_160MS_MODEL_ID }
        val nemotron320 = CATALOG.first { it.id == NEMOTRON_320MS_MODEL_ID }
        val nemotron1120 = CATALOG.first { it.id == NEMOTRON_1120MS_MODEL_ID }
        assertEquals(NEMOTRON_160MS_MODEL_ID, nemotronModelIdForLatency(160))
        assertEquals(NEMOTRON_320MS_MODEL_ID, nemotronModelIdForLatency(320))
        assertEquals(NEMOTRON_MODEL_ID, nemotronModelIdForLatency(560))
        assertEquals(NEMOTRON_1120MS_MODEL_ID, nemotronModelIdForLatency(1120))
        assertEquals(NEMOTRON_MODEL_ID, nemotronModelIdForLatency(999))
        for (variant in listOf(nemotron160, nemotron320, nemotron1120)) {
            assertEquals(SttEngine.ONLINE_NEMOTRON, variant.sttEngine)
            assertEquals(setOf("encoder.int8.onnx", "decoder.int8.onnx", "joiner.int8.onnx", "tokens.txt", "silero_vad.onnx"), variant.installs.keys)
        }
        assertEquals(657_601_518L, nemotron160.installs["encoder.int8.onnx"])
        assertEquals(657_601_518L, nemotron320.installs["encoder.int8.onnx"])
        assertEquals(657_601_521L, nemotron1120.installs["encoder.int8.onnx"])

        // 모든 신규 STT·화자 구분 파일의 SHA-256 64자 소문자 hex 및 URL 검증
        val allNewModels = listOf(qwen, whisperSmall, whisperTurbo, nemotron160, nemotron320, nemotron1120) + DIARIZATION_CATALOG
        for (newModel in allNewModels) {
            for (file in newModel.files) {
                assertTrue("${newModel.id}: ${file.sha256}", hex64.matches(file.sha256))
                assertTrue("${newModel.id}: ${file.bytes}", file.bytes > 0L)
                assertFalse("${newModel.id}: ${file.url}", file.url.contains("/resolve/main/"))
            }
        }
        for (dModel in DIARIZATION_CATALOG) {
            assertEquals(ModelKind.DIARIZATION, dModel.kind)
        }
        assertEquals(1_540_506L, DIARIZATION_CATALOG.first { it.id == DIARIZATION_PYANNOTE_ID }.downloadBytes)
        assertEquals(28_281_165L, DIARIZATION_CATALOG.first { it.id == DIARIZATION_CAMPPLUS_ID }.downloadBytes)
        assertEquals(101_405_493L, DIARIZATION_CATALOG.first { it.id == DIARIZATION_TITANET_ID }.downloadBytes)
        assertEquals(
            "d582f4b4c6b48205de7e0643c57df0df5615a3c176189be3fc461e9d18827b5d",
            DIARIZATION_CATALOG.first { it.id == DIARIZATION_PYANNOTE_ID }.files.single().sha256,
        )
        assertEquals(
            "53cab20ba8f2eb2f6e2d89ecc18e88ef3222169b61b4419cbc13666744a4574b",
            DIARIZATION_CATALOG.first { it.id == DIARIZATION_CAMPPLUS_ID }.files.single().sha256,
        )
        assertEquals(
            "d51abcf31717ef28162f26acb9d44dd4127c3d44c9b8624f699f3425daca8e77",
            DIARIZATION_CATALOG.first { it.id == DIARIZATION_TITANET_ID }.files.single().sha256,
        )
    }

    @Test
    fun `installPath가 있는 파일은 하위 폴더에 원자적으로 설치되고 경로 이탈은 거부된다`() = runBlocking {
        server.files["/vocab.json"] = weights
        val nested = model(
            RemoteFile("${server.url}/vocab.json", weights.size.toLong(), sha(weights), installPath = "tokenizer/vocab.json"),
        )
        assertEquals(ModelState.Ready, store(nested).install("m"))
        assertArrayEquals(weights, root.resolve("m/tokenizer/vocab.json").readBytes())
        assertTrue(leftovers().isEmpty())
        root.resolve("m").deleteRecursively()

        for (badPath in listOf("../evil", "/etc/passwd", "tokenizer/../evil", "a\\b")) {
            val bad = model(
                RemoteFile("${server.url}/vocab.json", weights.size.toLong(), sha(weights), installPath = badPath),
            )
            assertEquals(badPath, ModelState.Failed(ModelFailure.CORRUPT), store(bad).install("m"))
            assertFalse(root.resolve("m").exists())
        }
    }

    @Test
    fun `isTlsCertificateFailure는 TLS 예외와 중첩·순환 cause를 안전하게 판별한다`() {
        assertFalse(isTlsCertificateFailure(SSLHandshakeException("handshake failed")))
        assertTrue(isTlsCertificateFailure(SSLHandshakeException("PKIX path building failed")))
        assertTrue(
            isTlsCertificateFailure(
                SSLHandshakeException("PKIX path building failed").apply {
                    initCause(SSLHandshakeException(null))
                },
            ),
        )
        assertTrue(isTlsCertificateFailure(IOException("wrapped", CertPathValidatorException("untrusted"))))
        assertTrue(isTlsCertificateFailure(IOException("wrapped", CertPathBuilderException("no path"))))
        assertTrue(isTlsCertificateFailure(IOException("wrapped", CertificateException("expired"))))
        assertTrue(isTlsCertificateFailure(javax.net.ssl.SSLPeerUnverifiedException("Hostname not verified")))
        assertTrue(isTlsCertificateFailure(javax.net.ssl.SSLHandshakeException("Trust anchor for certification path not found.")))
        // 일시적 연결 끊김/리셋 SSLException은 재시도를 위해 TLS 영구 오류로 분류하지 않는다.
        assertFalse(isTlsCertificateFailure(javax.net.ssl.SSLException("Read error: Connection reset by peer")))
        assertFalse(isTlsCertificateFailure(javax.net.ssl.SSLHandshakeException("Connection closed by peer")))
        assertFalse(isTlsCertificateFailure(IOException("connection reset")))

        val first = IOException("loop-a")
        val second = IOException("loop-b", first)
        first.initCause(second)
        assertFalse(isTlsCertificateFailure(first))

        val tlsLeaf = CertPathValidatorException("bad cert")
        val outer = IOException("outer", IOException("middle", tlsLeaf))
        assertTrue(isTlsCertificateFailure(outer))
        assertEquals(R.string.models_error_tls, ModelFailure.TLS.text())
    }

    @Test
    fun `TLS 인증서 미신뢰 서버는 재시도 없이 즉시 TLS 실패하고 단순 연결 종료는 재시도한다`() = runBlocking {
        // 1) keytool로 임시 자체 서명 X.509 인증서를 만들어 실제 SSLContext 서버를 띄운다.
        val ksFile = base.resolve("test-server.p12")
        ksFile.delete()
        val keytool = ProcessBuilder(
            "keytool", "-genkeypair",
            "-alias", "srv",
            "-keyalg", "EC",
            "-dname", "CN=127.0.0.1",
            "-ext", "SAN=ip:127.0.0.1",
            "-validity", "2",
            "-storetype", "PKCS12",
            "-keystore", ksFile.absolutePath,
            "-storepass", "changeit",
            "-keypass", "changeit",
        ).redirectErrorStream(true).start()
        val ktOut = keytool.inputStream.bufferedReader().readText()
        assertEquals("keytool failed: $ktOut", 0, keytool.waitFor())

        val ks = java.security.KeyStore.getInstance("PKCS12").apply {
            ksFile.inputStream().use { load(it, "changeit".toCharArray()) }
        }
        val kmf = javax.net.ssl.KeyManagerFactory.getInstance(javax.net.ssl.KeyManagerFactory.getDefaultAlgorithm()).apply {
            init(ks, "changeit".toCharArray())
        }
        val sslContext = javax.net.ssl.SSLContext.getInstance("TLS").apply {
            init(kmf.keyManagers, null, null)
        }
        val realTlsServer = sslContext.serverSocketFactory.createServerSocket(0) as SSLServerSocket
        val realAccepted = AtomicInteger(0)
        val realWorker = thread(isDaemon = true) {
            while (!realTlsServer.isClosed) {
                val client = try {
                    realTlsServer.accept()
                } catch (_: IOException) {
                    break
                }
                realAccepted.incrementAndGet()
                try {
                    (client as javax.net.ssl.SSLSocket).startHandshake()
                } catch (_: IOException) {
                } finally {
                    try {
                        client.close()
                    } catch (_: IOException) {
                    }
                }
            }
        }
        try {
            val file = RemoteFile("https://127.0.0.1:${realTlsServer.localPort}/m.bin", content.size.toLong(), sha(content))
            assertEquals(ModelState.Failed(ModelFailure.TLS), store(model(file)).install("m"))
            assertEquals(1, realAccepted.get())
        } finally {
            realTlsServer.close()
            realWorker.join(2_000)
        }

        // 2) 인증서 오류 없이 핸드셰이크 도중 단순 연결 종료된 경우 재시도 후 NETWORK로 분류된다.
        val dropServer = ServerSocket(0)
        val dropAccepted = AtomicInteger(0)
        val dropWorker = thread(isDaemon = true) {
            while (!dropServer.isClosed) {
                val client = try {
                    dropServer.accept()
                } catch (_: IOException) {
                    break
                }
                dropAccepted.incrementAndGet()
                try {
                    client.inputStream.read()
                } catch (_: IOException) {
                } finally {
                    try {
                        client.close()
                    } catch (_: IOException) {
                    }
                }
            }
        }
        try {
            val file = RemoteFile("https://127.0.0.1:${dropServer.localPort}/m.bin", content.size.toLong(), sha(content))
            assertEquals(ModelState.Failed(ModelFailure.NETWORK), store(model(file)).install("m"))
            assertEquals(4, dropAccepted.get())
        } finally {
            dropServer.close()
            dropWorker.join(2_000)
        }
    }

    /** 응답을 끊거나 멈출 수 있는 작은 HTTP 서버. */
    private class Server : AutoCloseable {
        private val socket = ServerSocket(0)
        private val open = CopyOnWriteArrayList<Socket>()
        val url = "http://127.0.0.1:${socket.localPort}"
        val files = java.util.concurrent.ConcurrentHashMap<String, ByteArray>()
        val ranges = CopyOnWriteArrayList<String?>()

        /** 응답마다 이만큼만 보내고 끊는다. */
        @Volatile var cutAfter: Int? = null

        /** 이만큼 보낸 뒤 연결을 둔 채 멈춘다. */
        @Volatile var stallAfter: Int? = null
        @Volatile var ignoreRange = false

        init {
            thread(isDaemon = true) {
                while (!socket.isClosed) {
                    val client = try { socket.accept() } catch (_: java.io.IOException) { break }
                    open += client
                    thread(isDaemon = true) { try { serve(client) } catch (_: java.io.IOException) {} }
                }
            }
        }

        private fun serve(client: Socket) {
            val lines = generateSequence(client.getInputStream().bufferedReader()::readLine).takeWhile { it.isNotEmpty() }.toList()
            val range = lines.find { it.startsWith("Range:", ignoreCase = true) }?.substringAfter(':')?.trim()
            ranges += range
            val out = client.getOutputStream()
            val body = files[lines.first().split(' ')[1]]
            if (body == null) {
                out.write("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".toByteArray())
                return client.close()
            }
            val from = range?.takeUnless { ignoreRange }?.removePrefix("bytes=")?.removeSuffix("-")?.toInt() ?: 0
            val head = if (from > 0) {
                "206 Partial Content\r\nContent-Range: bytes $from-${body.size - 1}/${body.size}"
            } else {
                "200 OK"
            }
            out.write("HTTP/1.1 $head\r\nContent-Length: ${body.size - from}\r\nConnection: close\r\n\r\n".toByteArray())
            val stall = stallAfter
            out.write(body, from, minOf(body.size - from, cutAfter ?: stall ?: Int.MAX_VALUE))
            out.flush()
            if (stall == null) client.close()
        }

        override fun close() {
            socket.close()
            open.forEach { it.close() }
        }
    }
}
