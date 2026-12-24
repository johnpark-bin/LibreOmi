package org.libreomi.app.platform

import org.junit.Assert.assertEquals
import org.junit.Test
import uniffi.libreomi.Task

class RemindersTest {
    private fun task(id: Long, due: Long?, done: Boolean = false) = Task(
        id = "$id",
        title = "태스크 $id",
        description = null,
        dueDate = due,
        createdAt = 0,
        sourceConversationId = null,
        isCompleted = done,
        notificationId = id,
    )

    private fun plan(armed: Long?, now: Long, vararg tasks: Task) =
        planReminders(tasks.toList(), armed, now).let { plan -> plan.due.map { it.notificationId } to plan.next }

    @Test
    fun `다음 알람은 끝나지 않은 태스크의 가장 이른 마감이다`() {
        val tasks = arrayOf(task(1, 300), task(2, 200), task(3, 150, done = true), task(4, null), task(5, 50))
        assertEquals(emptyList<Long>() to 200L, plan(armed = null, now = 100, *tasks))
        assertEquals(emptyList<Long>() to null, plan(armed = 200, now = 100))
    }

    @Test
    fun `알람이 늦으면 그사이 마감된 것을 모두 알린다`() {
        val tasks = arrayOf(task(1, 200), task(2, 250), task(3, 400), task(4, 210, done = true))
        assertEquals(listOf(1L, 2L) to 400L, plan(armed = 200, now = 260, *tasks))
        // 알린 뒤에는 다음 마감만 남는다.
        assertEquals(emptyList<Long>() to 400L, plan(armed = 400, now = 261, *tasks))
    }

    @Test
    fun `이미 지난 마감으로 만든 태스크는 울리지 않는다`() {
        assertEquals(emptyList<Long>() to 500L, plan(armed = 500, now = 300, task(1, 100), task(2, 500)))
        assertEquals(listOf(2L) to null, plan(armed = 500, now = 500, task(1, 100), task(2, 500)))
    }

    @Test
    fun `마감을 미루거나 지우면 걸어 둔 시각에 울리지 않는다`() {
        assertEquals(emptyList<Long>() to 900L, plan(armed = 200, now = 200, task(1, 900)))
        assertEquals(emptyList<Long>() to null, plan(armed = 200, now = 200))
    }
}
