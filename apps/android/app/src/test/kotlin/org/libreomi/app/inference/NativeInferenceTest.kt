package org.libreomi.app.inference

import java.io.File
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import uniffi.weft.LocalLlmMessage
import uniffi.weft.LocalLlmRequest
import uniffi.weft.SttSinkHandleInterface

/**
 * 실제 모델을 호스트에서 돌린다. `WEFT_MODELS`(구 `LIBREOMI_MODELS`)가 없으면 건너뛴다. 준비는 docs/manual/build.md에 있다.
 * 폰에서의 확인은 androidTest의 `InferenceDeviceTest`가 한다.
 */
class NativeInferenceTest {
    private fun env(name: String, legacy: String): String? =
        System.getenv(name)?.ifBlank { null } ?: System.getenv(legacy)?.ifBlank { null }

    private val root = env("WEFT_MODELS", "LIBREOMI_MODELS")?.let(::File)
    private val inference by lazy {
        LocalInference(root!!, { Long.MAX_VALUE }, CoroutineScope(Dispatchers.Default))
    }

    private fun need(kind: ModelKind) {
        assumeTrue("모델 없음", root != null && CATALOG.any { it.kind == kind && it.installedIn(root) != null })
    }

    @Test
    fun `녹음을 전사한다`() {
        need(ModelKind.STT)
        val wav = env("WEFT_WAV", "LIBREOMI_WAV")
        assumeTrue("음성 없음", wav != null)
        // 16 kHz 모노 PCM16 WAV. 헤더는 44바이트다.
        val pcm = File(wav!!).readBytes().drop(44).toByteArray()
        val lines = CopyOnWriteArrayList<String>()
        val done = CountDownLatch(1)
        val sink = object : SttSinkHandleInterface {
            override fun ready() = Unit
            override fun overloaded() = Unit
            override fun partial(text: String) = Unit
            override fun segment(text: String, startAt: Long, endAt: Long) {
                lines += "$startAt-$endAt $text"
            }
            override fun segmentWithSpeaker(text: String, startAt: Long, endAt: Long, speakerId: Long) {
                segment(text, startAt, endAt)
            }
            override fun finished() = done.countDown()
            override fun failed(reason: String) {
                lines += "실패 $reason"
                done.countDown()
            }
        }
        val began = System.nanoTime()
        val stream = inference.openStt("", env("WEFT_LANG", "LIBREOMI_LANG").orEmpty(), sink)
        for (from in pcm.indices step 3_200) {
            stream.feed(pcm.copyOfRange(from, minOf(from + 3_200, pcm.size)), from / 32L)
        }
        stream.finish()
        assertTrue(done.await(5, TimeUnit.MINUTES))
        println("전사 ${pcm.size / 32} ms, 처리 ${(System.nanoTime() - began) / 1_000_000} ms\n" + lines.joinToString("\n"))
        assertTrue(lines.isNotEmpty() && lines.none { it.startsWith("실패") })
    }

    @Test
    fun `요약하고 바로 취소된다`() {
        need(ModelKind.LLM)
        val schema = """{"type":"object","properties":{"title":{"type":"string"},"tasks":{"type":"array","items":{"type":"string"}}},"required":["title","tasks"]}"""
        fun ask(text: String, schema: String?) = LocalLlmRequest(
            "대화를 읽고 제목과 할 일을 JSON으로 쓴다.", listOf(LocalLlmMessage(true, text)), 512u, schema,
        )
        var began = System.nanoTime()
        fun ms() = (System.nanoTime() - began) / 1_000_000
        val reply = inference.complete("", ask("내일 오전 열 시에 치과에 가야 해. 예약 확인 전화도 하자.", schema)) { false }
        println("요약 ${ms()} ms: $reply")
        assertTrue(reply.trimStart().startsWith("{") && "title" in reply)

        // 한도까지 채운 입력도 받는다.
        began = System.nanoTime()
        val line = "그래서 다음 주 수요일까지 견적서를 보내고 회의실도 예약하기로 했어요. "
        val long = inference.complete("", ask(line.repeat(MAX_INPUT_CHARS / line.length), schema)) { false }
        println("긴 요약 ${ms()} ms: $long")
        assertTrue(long.trimEnd().endsWith("}"))

        began = System.nanoTime()
        var asked = 0L
        val stopped = inference.complete("", ask("바다를 주제로 아주 긴 이야기를 써 줘.", null)) {
            (ms() > 1_500).also { if (it && asked == 0L) asked = ms() }
        }
        println("취소 ${ms() - asked} ms")
        assertEquals("", stopped)
        assertTrue(ms() - asked < 3_000)
    }
}
