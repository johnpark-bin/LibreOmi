package org.libreomi.app.inference

import java.util.concurrent.CountDownLatch
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.delay
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.libreomi.SttSinkHandleInterface

private const val T0 = 1_700_000_000_000L

class SpeechStreamTest {
    private val events = LinkedBlockingQueue<String>()
    private val sink = object : SttSinkHandleInterface {
        override fun ready() = add("ready")
        override fun overloaded() = add("overloaded")
        override fun partial(text: String) = Unit
        override fun finished() = add("finished")
        override fun failed(reason: String) = add("failed $reason")
        override fun segment(text: String, startAt: Long, endAt: Long) = add("$text ${startAt - T0} ${endAt - T0}")
        private fun add(event: String) {
            events += event
        }
    }

    /** 소리가 있는 창을 말로 본다. 실제 VAD처럼 0.25초 뒤에 알리고 0.5초 조용하면 끝낸다. */
    private inner class FakeEngine : SpeechEngine {
        var loud = 0
        var quiet = 0
        var speaking = false
        var accepted = 0
        val heard = LinkedBlockingQueue<Int>()
        val closed = CountDownLatch(1)

        /** 있으면 풀릴 때까지 막는다. */
        var gate: CountDownLatch? = null
        var error: Throwable? = null

        override fun isSpeech(window: FloatArray): Boolean {
            gate?.await()
            error?.let { throw it }
            if (window[0] != 0f) {
                loud += window.size
                quiet = 0
                if (loud > SpeechStream.MIN_SPEECH) speaking = true
            } else {
                loud = 0
                quiet += window.size
                if (quiet >= SpeechStream.MIN_SILENCE) speaking = false
            }
            return speaking
        }
        override fun accept(samples: FloatArray): String {
            accepted += samples.count { it != 0f }
            return "말"
        }
        override fun endUtterance() = "말".also {
            heard += accepted
            accepted = 0
        }
        override fun resetSpeech() {
            speaking = false
            loud = 0
        }
        override fun close() = closed.countDown()
    }

    private val engine = FakeEngine()
    private val stream = SpeechStream(engine, sink)

    /** `ms`만큼의 소리나 침묵을 0.1초씩 넣고 다음 시각을 돌려준다. */
    private fun feed(at: Long, ms: Int, loud: Boolean): Long {
        val chunk = ByteArray(3_200) { if (loud) 1 else 0 }
        repeat(ms / 100) { stream.feed(chunk, T0 + at + it * 100) }
        return at + ms
    }

    private fun next() = events.poll(5, TimeUnit.SECONDS)

    /** `text 시작 끝`의 시각이 앞 여백(200 ms) 안에서 맞는지 본다. */
    private fun assertSegment(start: Long, end: Long) {
        val event = generateSequence { next() }.first { it != "overloaded" && it != "ready" }
        val (text, from, to) = event.split(' ')
        assertEquals("말", text)
        assertTrue("start $from", from.toLong() in start - 200..start + 50)
        assertTrue("end $to", to.toLong() in end - 50..end + 50)
    }

    @Test
    fun `발화마다 시각이 맞는 조각을 낸다`() {
        stream.start()
        var at = feed(0, 1_000, false)
        at = feed(at, 2_000, true)
        at = feed(at, 1_000, false)
        at = feed(at, 700, true)
        stream.finish()
        assertSegment(1_000, 3_000)
        // 끝나지 않은 발화도 정지할 때 나온다.
        assertSegment(4_000, 4_700)
        assertEquals("finished", next())
        assertTrue(engine.closed.await(5, TimeUnit.SECONDS))
        assertEquals(0u, stream.feed(ByteArray(3_200), T0))
        assertNull(events.poll())
    }

    @Test
    fun `끊어 말한 첫 낱말도 인식기에 넣고 앞 발화는 다시 넣지 않는다`() {
        stream.start()
        var at = feed(0, 1_000, true)
        at = feed(at, 600, false)
        // VAD가 말로 세지 않는 짧은 소리 뒤에 말이 이어진다.
        at = feed(at, 200, true)
        at = feed(at, 200, false)
        feed(at, 1_000, true)
        stream.finish()
        assertTrue(engine.closed.await(5, TimeUnit.SECONDS))
        val (first, second) = engine.heard.map { it / 16 }
        assertTrue("$first", first in 950..1_050)
        assertTrue("$second", second in 1_150..1_250)
    }

    @Test
    fun `빠진 오디오 위로 조각이 걸치지 않는다`() {
        stream.start()
        val at = feed(0, 1_000, true)
        feed(at + 60_000, 1_000, true)
        stream.finish()
        assertSegment(0, 1_000)
        assertSegment(61_000, 62_000)
        assertEquals("finished", next())
    }

    @Test
    fun `쉬지 않는 말은 30초에서 끊는다`() {
        stream.start()
        feed(0, 40_000, true)
        stream.finish()
        assertSegment(0, 30_000)
        assertSegment(30_000, 40_000)
        assertEquals("finished", generateSequence { next() }.first { it != "ready" })
    }

    @Test
    fun `밀린 길이를 돌려주고 밀리면 알린다`() {
        val gate = CountDownLatch(1)
        engine.gate = gate
        stream.start()
        assertEquals(100u, stream.feed(ByteArray(3_200), T0))
        assertEquals(100u, stream.feed(ByteArray(0), T0))
        feed(100, 19_900, false)
        assertNull(events.poll())
        assertEquals(20_100u, stream.feed(ByteArray(3_200), T0 + 20_000))
        assertEquals("overloaded", events.poll())
        gate.countDown()
        assertEquals("ready", next())
        stream.finish()
        assertEquals("finished", next())
        assertEquals(0u, stream.feed(ByteArray(0), T0))
    }

    @Test
    fun `버리면 남은 것을 처리하지 않고 닫는다`() {
        val gate = CountDownLatch(1)
        engine.gate = gate
        stream.start()
        feed(0, 60_000, true)
        stream.abort()
        stream.abort()
        // 쓰는 중에는 닫지 않는다.
        assertEquals(1, engine.closed.count)
        gate.countDown()
        assertTrue(engine.closed.await(1, TimeUnit.SECONDS))
        assertEquals("overloaded", events.poll())
        assertNull(events.poll())
    }

    @Test
    fun `인식기가 실패하면 알리고 닫는다`() {
        engine.error = OutOfMemoryError()
        stream.start()
        feed(0, 1_000, true)
        assertEquals("failed recognizer: OutOfMemoryError", next())
        assertTrue(engine.closed.await(5, TimeUnit.SECONDS))
    }

    @Test
    fun `PCM을 부호 있는 리틀엔디언으로 읽는다`() {
        assertArrayEquals(
            floatArrayOf(0f, -1f, 32_767 / 32_768f, 128 / 32_768f),
            toFloats(byteArrayOf(0, 0, 0, -128, -1, 127, -128, 0, 9)), 0f,
        )
    }

    @Test
    fun `쓰는 중인 모델은 닫지 않고 쉬면 닫는다`() = runBlocking {
        fun model(id: String) = CatalogModel(id, ModelKind.LLM, id, true, emptyList(), 0)
        val log = LinkedBlockingQueue<String>()
        val pool = IdlePool(this, 200, { it.id.also { id -> log += "open $id" } }, { log += "close $it" })
        val a1 = pool.acquire(model("a"))
        val a2 = pool.acquire(model("a"))
        a1.close()
        a1.close()
        val b = pool.acquire(model("b"))
        assertEquals(listOf("open a", "open b"), log.toList())
        a2.close()
        assertEquals("close a", log.last())
        b.close()
        delay(100)
        pool.acquire(model("b")).close()
        delay(150)
        assertEquals("close a", log.last())
        delay(200)
        assertEquals("close b", log.last())
        assertEquals(4, log.size)
    }
}
