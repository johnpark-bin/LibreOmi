package org.libreomi.app.device

import kotlin.random.Random
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PoliciesTest {
    @Test
    fun `재연결 간격은 60초까지 두 배씩 늘고 10퍼센트 안에서 흔들린다`() {
        for (seed in 0..50) {
            val backoff = Backoff(Random(seed))
            for (base in listOf(5_000, 10_000, 20_000, 40_000, 60_000, 60_000)) {
                val wait = backoff.next(heldMs = 0)
                assertTrue("$base: $wait", wait in base * 9L / 10..base * 11L / 10)
            }
            repeat(100) { assertTrue(backoff.next(0) in 54_000..66_000) }
        }
    }

    @Test
    fun `제대로 이어졌던 연결이 끊기면 바로 기다리고 간격도 처음으로 돌아간다`() {
        val backoff = Backoff()
        repeat(4) { backoff.next(0) }
        assertEquals(0, backoff.next(heldMs = 30_000))
        assertTrue(backoff.next(heldMs = 0) <= 5_500)
        // 붙자마자 끊기는 연결은 실패로 센다.
        assertTrue(backoff.next(heldMs = 29_999) >= 9_000)
    }

    @Test
    fun `잠깐의 연결 실패만 두 번 더 해 본다`() {
        assertEquals(listOf(1_000L, 2_000L, null), (1..3).map { connectRetryDelay(133, it) })
        assertEquals(1_000L, connectRetryDelay(257, 1))
        assertEquals(null, connectRetryDelay(8, 1))
    }

    @Test
    fun `이름 가운데에 omi가 든 기기는 Omi가 아니다`() {
        for (name in listOf("Omi", "omi", "Omi DevKit 2", "OmiGlass", "My Omi")) assertTrue(name, looksLikeOmi(name, false))
        for (name in listOf("", "Xiaomi Band", "Naomi")) assertFalse(name, looksLikeOmi(name, false))
        assertTrue(looksLikeOmi("", advertisesOmi = true))
    }

    @Test
    fun `배터리는 단계마다 한 번 알리고 충전되면 다시 알린다`() {
        fun told(vararg percents: Int) = BatteryAlert().let { alert -> percents.map(alert::next) }
        val low = BatteryAlert.Level.LOW
        val critical = BatteryAlert.Level.CRITICAL
        assertEquals(listOf(null, low, null, critical, null), told(51, 50, 21, 20, 5))
        // 처음부터 바닥이면 부족해지고 있다고 또 알리지 않는다.
        assertEquals(listOf(critical, null, null), told(15, 14, 30))
        assertEquals(listOf(critical, null, critical), told(20, 21, 20))
        assertEquals(listOf(low, null, low), told(40, 51, 50))
    }
}
