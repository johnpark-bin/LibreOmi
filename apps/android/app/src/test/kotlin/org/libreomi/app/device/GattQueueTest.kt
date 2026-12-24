package org.libreomi.app.device

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.async
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class GattQueueTest {
    private var stuck = 0
    private val queue = GattQueue(onStuck = { stuck++ })
    private val started = mutableListOf<String>()

    private suspend fun op(key: String, accepted: Boolean = true) = queue.run<Int>(key, 1_000) {
        started += key
        accepted
    }

    @Test
    fun `작업은 앞의 콜백이 온 뒤에 시작한다`() = runTest {
        val a = async { op("a") }
        val b = async { op("b") }
        runCurrent()
        assertEquals(listOf("a"), started)
        // 다른 작업의 콜백은 기다리던 작업을 끝내지 않는다.
        queue.complete("b", 9)
        runCurrent()
        assertFalse(a.isCompleted)
        queue.complete("a", 1)
        runCurrent()
        assertEquals(listOf("a", "b"), started)
        queue.complete("b", 2)
        assertEquals(1 to 2, a.await() to b.await())
    }

    @Test
    fun `거절되거나 실패한 작업은 다음 작업을 막지 않는다`() = runTest {
        assertNull(op("refused", accepted = false))
        val failed = async { op("a") }
        runCurrent()
        queue.complete("a", null)
        assertNull(failed.await())
        val next = async { op("b") }
        runCurrent()
        queue.complete("b", 3)
        assertEquals(3, next.await())
        assertEquals(0, stuck)
    }

    @Test
    fun `콜백이 오지 않으면 연결을 버린다`() = runTest {
        val lost = async { op("a") }
        val waiting = async { op("b") }
        advanceTimeBy(999)
        assertFalse(lost.isCompleted)
        advanceTimeBy(2)
        assertNull(lost.await())
        assertNull(waiting.await())
        assertEquals(1, stuck)
        // 스택이 아직 앞의 작업을 붙들고 있으니 새로 시작하지 않는다.
        assertEquals(listOf("a"), started)
    }

    @Test
    fun `끊기면 기다리던 작업이 바로 끝난다`() = runTest {
        val a = async { op("a") }
        val b = async { op("b") }
        runCurrent()
        queue.close()
        runCurrent()
        assertTrue(a.isCompleted && b.isCompleted)
        assertNull(a.await())
        assertNull(b.await())
        assertEquals(0, stuck)
        assertEquals(0, testScheduler.currentTime)
    }

    @Test
    fun `부른 쪽이 취소돼도 다음 작업은 콜백을 기다린다`() = runTest {
        val cancelled = launch { op("a") }
        runCurrent()
        cancelled.cancel()
        val next = async { op("b") }
        runCurrent()
        assertEquals(listOf("a"), started)
        queue.complete("a", 1)
        runCurrent()
        assertEquals(listOf("a", "b"), started)
        queue.complete("b", 2)
        assertEquals(2, next.await())
    }
}
