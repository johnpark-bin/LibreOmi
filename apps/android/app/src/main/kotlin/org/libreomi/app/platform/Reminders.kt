package org.libreomi.app.platform

import android.app.AlarmManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.Build
import android.util.Log
import androidx.core.content.edit
import kotlinx.coroutines.flow.conflate
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.merge
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withTimeoutOrNull
import org.libreomi.app.App
import org.libreomi.app.AppData
import uniffi.weft.CoreException
import uniffi.weft.Event
import uniffi.weft.State
import uniffi.weft.Task
import uniffi.weft.Topic

data class ReminderPlan(val due: List<Task>, val next: Long?)

/**
 * 지금 알릴 태스크와 다음 알람 시각. [armed]는 걸어 둔 알람의 시각이다. 그 뒤로 지금까지 마감된 것만
 * 알리므로, 알람이 늦거나 폰이 꺼져 있었어도 빠지지 않고 이미 지난 마감으로 만든 태스크는 울리지 않는다.
 */
fun planReminders(tasks: List<Task>, armed: Long?, now: Long): ReminderPlan {
    val open = tasks.filter { !it.isCompleted && it.dueDate != null }
    return ReminderPlan(
        due = if (armed == null) emptyList() else open.filter { it.dueDate!! in armed..now },
        next = open.mapNotNull { it.dueDate }.filter { it > now }.minOrNull(),
    )
}

/** 가장 이른 마감에 알람 하나만 건다. 울리면 알리고 다음 것을 건다. 태스크마다 취소할 것이 없다. */
class Reminders(
    private val context: Context,
    private val data: AppData,
    private val notifications: Notifications,
) {
    private val alarms = context.getSystemService(AlarmManager::class.java)
    private val prefs = context.getSharedPreferences("reminders", Context.MODE_PRIVATE)
    private val lock = Mutex()

    /** 태스크나 설정이 바뀔 때마다 다시 맞춘다. 시작할 때도 한 번 한다. */
    suspend fun follow() {
        val tasks = data.events.filter { it is Event.Changed && it.topic == Topic.TASKS }.map { }
        val settings = data.settings.map { it.notifyTaskReminders to it.exactTaskReminders }.distinctUntilChanged().map { }
        merge(tasks, settings).conflate().collect { sync() }
    }

    suspend fun sync() = lock.withLock {
        val tasks = try {
            if (data.settings.value.notifyTaskReminders) data.io { tasks() } else emptyList()
        } catch (e: CoreException) {
            Log.e(AndroidLog.TAG, "task=reminder.sync result=failed error=${e.javaClass.simpleName}")
            return@withLock
        }
        val armed = prefs.getLong(ARMED, 0).takeIf { it > 0 }
        val plan = planReminders(tasks, armed, System.currentTimeMillis())
        plan.due.forEach(notifications::taskDue)
        arm(plan.next)
        prefs.edit { if (plan.next == null) remove(ARMED) else putLong(ARMED, plan.next) }
        Log.i(AndroidLog.TAG, "task=reminder.sync result=ok due=${plan.due.size} armed=${plan.next != null}")
    }

    private fun arm(at: Long?) {
        val intent = PendingIntent.getBroadcast(
            context,
            0,
            Intent(context, ReminderReceiver::class.java),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        if (at == null) return alarms.cancel(intent)
        // 권한을 거두면 시스템이 정확한 알람을 지운다. 그 알람은 앱을 다시 열거나 재부팅할 때 돌아온다.
        if (data.settings.value.exactTaskReminders && canBeExact()) {
            try {
                return alarms.setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at, intent)
            } catch (_: SecurityException) {
                // 확인한 뒤에 권한이 사라졌다.
            }
        }
        alarms.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at, intent)
    }

    private fun canBeExact() = Build.VERSION.SDK_INT < Build.VERSION_CODES.S || alarms.canScheduleExactAlarms()

    private companion object {
        const val ARMED = "armed"
    }
}

/** 알람, 재부팅, 앱 갱신, 시각·시간대·정확한 알람 권한 변경. 어느 것이든 다시 맞추면 된다. */
class ReminderReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val graph = (context.applicationContext as App).graph
        val pending = goAsync()
        graph.scope.launch {
            try {
                withTimeoutOrNull(8_000) {
                    // 재부팅 뒤 서비스를 띄울 수 있는 것은 이 방송을 받은 때뿐이다.
                    if (graph.data.settings.value.mcpEnabled) McpService.set(context, on = true)
                    // 갱신하면 녹음하던 프로세스가 끝난다. 앱을 열 때까지 기다리지 않고 잇는다.
                    val replaced = intent.action == Intent.ACTION_MY_PACKAGE_REPLACED
                    if (replaced) graph.resumeDevice()
                    graph.silence.sync()
                    graph.reminders.sync()
                    graph.widgets.refresh()
                    // 방송을 끝내면 시스템이 프로세스를 얼릴 수 있다. 녹음 서비스가 뜰 때까지 붙든다.
                    if (replaced) graph.session.snapshot.first { it != null && it.state != State.IDLE }
                }
            } finally {
                pending.finish()
            }
        }
    }
}
