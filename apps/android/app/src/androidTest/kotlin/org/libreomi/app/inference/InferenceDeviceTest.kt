package org.libreomi.app.inference

import android.os.Debug
import android.util.Log
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.libreomi.app.App
import org.libreomi.app.platform.AndroidLog
import uniffi.weft.LocalLlmMessage
import uniffi.weft.LocalLlmRequest
import uniffi.weft.SttSinkHandleInterface

/**
 * 앱의 내려받기 경로로 실제 모델을 받아 돌린다. 네트워크와 빈 공간(전사 3 GB, LLM 5 GB)이 필요하고
 * 이미 받은 모델은 다시 받지 않는다. 실행 방법은 docs/manual/build.md에 있다.
 */
@RunWith(AndroidJUnit4::class)
class InferenceDeviceTest {
    private val app = InstrumentationRegistry.getInstrumentation().targetContext.applicationContext as App
    private val models = app.graph.models
    private val inference = LocalInference(app, CoroutineScope(Dispatchers.Default))

    private fun report(line: String) = Log.i(AndroidLog.TAG, "test=inference $line pss_mb=${Debug.getPss() / 1024}")

    private fun install(id: String) = runBlocking {
        val began = System.nanoTime()
        models.download(id)
        val end = withTimeout(TimeUnit.MINUTES.toMillis(40)) {
            models.states.first { it[id] == ModelState.Ready || it[id] is ModelState.Failed }[id]
        }
        report("install=$id state=$end ms=${since(began)}")
        assertEquals(ModelState.Ready, end)
    }

    private fun since(began: Long) = (System.nanoTime() - began) / 1_000_000

    /** `-e wav <경로>`의 16 kHz 모노 PCM16 WAV(헤더 44바이트)를 전사한다. */
    @Test
    fun transcribesRecording() {
        install("nemotron-3.5-streaming-560ms")
        val args = InstrumentationRegistry.getArguments()
        val wav = requireNotNull(args.getString("wav")) { "-e wav가 필요하다" }
        val pcm = File(wav).readBytes().drop(44).toByteArray()
        val segments = CopyOnWriteArrayList<String>()
        val failures = CopyOnWriteArrayList<String>()
        val done = CountDownLatch(1)
        val sink = object : SttSinkHandleInterface {
            override fun ready() = Unit
            override fun overloaded() = Unit
            override fun partial(text: String) = Unit
            override fun segment(text: String, startAt: Long, endAt: Long) {
                segments += "$startAt-$endAt $text"
            }
            override fun segmentWithSpeaker(text: String, startAt: Long, endAt: Long, speakerId: Long) {
                segment(text, startAt, endAt)
            }
            override fun finished() = done.countDown()
            override fun failed(reason: String) {
                failures += reason
                done.countDown()
            }
        }
        val opened = System.nanoTime()
        val stream = inference.openStt("", args.getString("lang").orEmpty(), sink)
        report("stt.open ms=${since(opened)}")
        val began = System.nanoTime()
        for (from in pcm.indices step 3_200) {
            stream.feed(pcm.copyOfRange(from, minOf(from + 3_200, pcm.size)), from / 32L)
        }
        stream.finish()
        assertTrue(done.await(10, TimeUnit.MINUTES))
        report("stt audio_ms=${pcm.size / 32} ms=${since(began)} segments=$segments")
        assertEquals(emptyList<String>(), failures)
        assertFalse(segments.isEmpty())
    }

    @Test
    fun cancelsDownloadThenSummarizes() {
        val id = "gemma-4-e2b"
        if (models.states.value[id] != ModelState.Ready) runBlocking {
            models.download(id)
            withTimeout(60_000) {
                models.states.first { ((it[id] as? ModelState.Downloading)?.received ?: 0) > 1_000_000 }
            }
            val began = System.nanoTime()
            models.cancel(id)
            withTimeout(5_000) { models.states.first { it[id] == ModelState.Missing } }
            report("download.cancel ms=${since(began)}")
            assertFalse(modelRoot(app).resolve(".tmp/$id").exists())
        }
        install(id)

        val schema = """{"type":"object","properties":{"title":{"type":"string"}},"required":["title"]}"""
        fun ask(system: String, text: String, schema: String?) =
            LocalLlmRequest(system, listOf(LocalLlmMessage(true, text)), 512u, schema)
        var began = System.nanoTime()
        val reply = inference.complete("", ask("대화를 읽고 제목을 JSON으로 쓴다.", "내일 오전 열 시에 치과에 가야 해. 예약 확인 전화도 하자.", schema)) { false }
        val onGpu = !modelRoot(app).resolve("$id/cache/gpu-failed").exists()
        report("llm.first gpu=$onGpu ms=${since(began)} reply=$reply")
        assertTrue("title" in reply)

        began = System.nanoTime()
        var asked = 0L
        val stopped = inference.complete("", ask("이야기를 길게 쓴다.", "바다를 주제로 아주 긴 이야기를 써 줘.", null)) {
            (since(began) > 1_000).also { if (it && asked == 0L) asked = since(began) }
        }
        report("llm.cancel ms=${since(began) - asked}")
        assertEquals("", stopped)
        assertTrue(asked > 0 && since(began) - asked < 5_000)
    }

    /**
     * 이미 설치된 공용 화자 구분 모델(`pyannote-segmentation-3.0` + `3dspeaker-campplus`)로
     * `-e wav <경로>`의 16 kHz 모노 PCM16 WAV를 실기기 ARM64에서 실행 검증한다(전사 텍스트 미출력, DB 무변경).
     */
    @Test
    fun diarizesRealWavOnDevice() {
        val args = InstrumentationRegistry.getArguments()
        val wavPath = requireNotNull(args.getString("wav")) { "-e wav가 필요하다" }
        val wavFile = File(wavPath)
        assertTrue("wav file missing: $wavPath", wavFile.isFile)
        val settings = app.graph.data.settings.value.copy(
            diarizationEnabled = true,
            diarizationEmbeddingModel = "campplus",
            diarizationThreshold = 0.5f,
            diarizationMaxSpeakers = 0u,
            diarizationThreads = 0u,
        )
        val readRes = readWav16kMonoPcm16(wavFile)
        assertTrue("expected valid 16kHz mono PCM16 WAV", readRes is WavFloatReadResult.Audio)
        val durSec = (readRes as WavFloatReadResult.Audio).samples.size / 16_000.0
        val began = System.nanoTime()
        val result = inference.diarizeWavTurns(wavFile, SENSE_VOICE_MODEL_ID, settings)
        val elapsedMs = since(began)
        assertTrue("expected Turns, got $result", result is DiarizeWavResult.Turns)
        val turns = (result as DiarizeWavResult.Turns).turns
        val uniq = turns.map { it.speakerId }.distinct().sorted()
        val rtf = (elapsedMs / 1_000.0) / durSec.coerceAtLeast(0.01)
        report("diarize.real dur_s=${"%.1f".format(durSec)} ms=$elapsedMs rtf=${"%.3f".format(rtf)} turns=${turns.size} uniq=$uniq")
        assertTrue("turns must not be empty", turns.isNotEmpty())
        assertEquals("speaker IDs must be compacted 0..N-1", (0L until uniq.size.toLong()).toList(), uniq)
    }
}
