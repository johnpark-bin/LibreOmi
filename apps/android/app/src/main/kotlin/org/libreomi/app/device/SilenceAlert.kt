package org.libreomi.app.device

import android.app.AlarmManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.os.SystemClock
import android.provider.Settings
import android.util.Log
import androidx.core.content.edit
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.libreomi.app.AppData
import org.libreomi.app.platform.AndroidLog
import org.libreomi.app.platform.Notifications
import org.libreomi.app.platform.ReminderReceiver
import uniffi.libreomi.Event

const val SILENCE_MS = 24 * 3_600_000L

/** 한 시점. [uptime]은 시계를 바꿔도 그대로지만 [boot]가 같을 때만 견줄 수 있다. */
data class Moment(val wall: Long, val uptime: Long, val boot: Int)

/** 조용해지기 시작한 때와, 그 뒤로 이미 알렸는지. */
data class Silence(val since: Moment, val alerted: Boolean = false)

/** [next]는 다음에 볼 때의 [Moment.uptime]. */
data class SilencePlan(val silence: Silence?, val alert: Boolean = false, val next: Long? = null)

/**
 * [watching]은 저장한 기기가 있고 일시 중지가 아닌 것이다. 아닌 동안에는 기록을 버리므로 기기를 등록하거나
 * 일시 중지를 풀면 그때부터 센다.
 */
fun planSilence(watching: Boolean, heard: Boolean, last: Silence?, now: Moment): SilencePlan {
    if (!watching) return SilencePlan(null)
    if (heard || last == null) return SilencePlan(Silence(now), next = now.uptime + SILENCE_MS)
    val since = last.since
    // 재부팅한 사이의 길이는 시계로만 안다. 시계가 뒤로 갔으면 지금부터 센다.
    val quiet = (if (since.boot == now.boot) now.uptime - since.uptime else now.wall - since.wall).coerceAtLeast(0)
    // 지금의 시계와 부팅에 맞춰 다시 적어, 그 뒤에 시계가 바뀌어도 길이가 그대로이게 한다.
    val moved = Moment(now.wall - quiet, now.uptime - quiet, now.boot)
    val alert = !last.alerted && quiet >= SILENCE_MS
    val alerted = last.alerted || alert
    return SilencePlan(Silence(moved, alerted), alert, if (alerted) null else moved.uptime + SILENCE_MS)
}

/** 하루 동안 Omi의 소리를 받지 못하면 한 번 알린다. 알람이 프로세스를 깨우고 `ReminderReceiver`가 [sync]를 부른다. */
class SilenceAlert(
    private val context: Context,
    private val data: AppData,
    private val notifications: Notifications,
    private val scope: CoroutineScope,
) {
    private val alarms = context.getSystemService(AlarmManager::class.java)
    private val prefs = context.getSharedPreferences("silence", Context.MODE_PRIVATE)
    private val lock = Mutex()
    @Volatile private var notedAt = -NOTE_MS

    suspend fun follow() {
        scope.launch { data.events.collect { if (it is Event.SdProgress) heard() } }
        data.settings.map { it.savedDeviceId.isNotEmpty() to it.recordingPaused }.distinctUntilChanged().collect { sync() }
    }

    /** 패킷마다 불린다. 하루를 재는 데는 10분 단위면 충분하므로 그보다 자주 남기지 않는다. */
    fun heard() {
        val now = SystemClock.elapsedRealtime()
        if (now - notedAt < NOTE_MS) return
        notedAt = now
        scope.launch { sync(heard = true) }
    }

    suspend fun sync(heard: Boolean = false) = lock.withLock {
        val settings = data.settings.value
        val watching = settings.savedDeviceId.isNotEmpty() && !settings.recordingPaused
        val plan = planSilence(watching, heard, load(), now())
        if (plan.alert) notifications.silent() else if (plan.silence?.alerted != true) notifications.clearSilent()
        arm(plan.next)
        save(plan.silence)
        Log.i(AndroidLog.TAG, "task=silence.sync result=ok heard=$heard alert=${plan.alert} armed=${plan.next != null}")
    }

    private fun now() = Moment(
        System.currentTimeMillis(),
        SystemClock.elapsedRealtime(),
        Settings.Global.getInt(context.contentResolver, Settings.Global.BOOT_COUNT, 0),
    )

    private fun load(): Silence? = if (WALL !in prefs) null else Silence(
        Moment(prefs.getLong(WALL, 0), prefs.getLong(UPTIME, 0), prefs.getInt(BOOT, 0)),
        prefs.getBoolean(ALERTED, false),
    )

    private fun save(silence: Silence?) = prefs.edit {
        if (silence == null) {
            clear()
        } else {
            putLong(WALL, silence.since.wall)
            putLong(UPTIME, silence.since.uptime)
            putInt(BOOT, silence.since.boot)
            putBoolean(ALERTED, silence.alerted)
        }
    }

    private fun arm(at: Long?) {
        val intent = PendingIntent.getBroadcast(
            context,
            // 0은 태스크 리마인더의 알람이다.
            1,
            Intent(context, ReminderReceiver::class.java),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        if (at == null) alarms.cancel(intent) else alarms.setAndAllowWhileIdle(AlarmManager.ELAPSED_REALTIME_WAKEUP, at, intent)
    }

    private companion object {
        const val NOTE_MS = 10 * 60_000L
        const val WALL = "wall"
        const val UPTIME = "uptime"
        const val BOOT = "boot"
        const val ALERTED = "alerted"
    }
}
