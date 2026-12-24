package org.libreomi.app.device

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SilenceAlertTest {
    private val hour = 3_600_000L
    private val start = Moment(wall = 1_000 * hour, uptime = 50 * hour, boot = 7)

    private fun later(hours: Long) = start.copy(wall = start.wall + hours * hour, uptime = start.uptime + hours * hour)
    private fun plan(last: Silence?, now: Moment, watching: Boolean = true, heard: Boolean = false) =
        planSilence(watching, heard, last, now)

    @Test
    fun `하루가 지나면 한 번만 알린다`() {
        val first = plan(null, start)
        assertEquals(SilencePlan(Silence(start), alert = false, next = 74 * hour), first)

        val early = plan(first.silence, later(23))
        assertFalse(early.alert)
        assertEquals(74 * hour, early.next)

        val due = plan(early.silence, later(24))
        assertTrue(due.alert)
        assertEquals(null, due.next)

        val again = plan(due.silence, later(72))
        assertFalse(again.alert)
        assertEquals(null, again.next)
    }

    @Test
    fun `소리가 다시 오면 풀리고 다음에 또 알린다`() {
        val back = plan(Silence(start, alerted = true), later(30), heard = true)
        assertEquals(SilencePlan(Silence(later(30)), alert = false, next = 104 * hour), back)
        assertFalse(plan(back.silence, later(53)).alert)
        assertTrue(plan(back.silence, later(54)).alert)
    }

    @Test
    fun `일시 중지했거나 기기가 없으면 알리지 않고 풀린 때부터 센다`() {
        val off = plan(Silence(start), later(48), watching = false)
        assertEquals(SilencePlan(null), off)
        // 일시 중지 중에 옮긴 녹음도 세기를 시작하지 않는다.
        assertEquals(SilencePlan(null), plan(null, later(48), watching = false, heard = true))

        val on = plan(off.silence, later(49))
        assertEquals(SilencePlan(Silence(later(49)), alert = false, next = 123 * hour), on)
    }

    @Test
    fun `시계를 바꿔도 지난 시간은 그대로다`() {
        for (shift in listOf(-900 * hour, 900 * hour)) {
            val changed = plan(Silence(start), later(5).let { it.copy(wall = it.wall + shift) })
            assertFalse(changed.alert)
            assertEquals(74 * hour, changed.next)
            // 바꾼 시계로 재부팅해도 이어서 센다.
            val rebooted = Moment(wall = start.wall + shift + 24 * hour, uptime = hour, boot = 8)
            assertTrue(plan(changed.silence, rebooted).alert)
        }
    }

    @Test
    fun `재부팅하면 꺼져 있던 시간까지 이어서 센다`() {
        val soon = plan(Silence(start), Moment(start.wall + 10 * hour, uptime = hour, boot = 8))
        assertFalse(soon.alert)
        assertEquals(15 * hour, soon.next)
        assertTrue(plan(soon.silence, Moment(start.wall + 24 * hour, 15 * hour, 8)).alert)

        assertTrue(plan(Silence(start), Moment(start.wall + 25 * hour, hour, 8)).alert)
        // 이미 알렸으면 재부팅해도 다시 알리지 않는다.
        assertFalse(plan(Silence(start, alerted = true), Moment(start.wall + 25 * hour, hour, 8)).alert)
    }

    @Test
    fun `재부팅 뒤 틀린 시계가 맞춰져도 잘못 알리지 않는다`() {
        val wrong = plan(Silence(start), Moment(wall = 0, uptime = hour, boot = 8))
        assertEquals(25 * hour, wrong.next)
        assertFalse(plan(wrong.silence, Moment(start.wall + 2 * hour, 2 * hour, 8)).alert)
    }
}
