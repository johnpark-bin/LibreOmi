package org.libreomi.app.platform

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import androidx.annotation.StringRes
import androidx.core.app.NotificationCompat
import java.util.Locale
import java.util.UUID
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import org.libreomi.app.AppData
import org.libreomi.app.MainActivity
import org.libreomi.app.R
import org.libreomi.app.device.BatteryAlert
import org.libreomi.app.session.RecordingSwitch
import org.libreomi.app.ui.Routes
import org.libreomi.app.widget.WIDGET_SOURCE_PHONE_MIC
import uniffi.weft.Notice
import uniffi.weft.Source
import uniffi.weft.Task

/** 앱이 내는 알림 전부. 알림 권한이 없으면 시스템이 버린다. */
class Notifications(private val context: Context, private val data: AppData) {
    private val manager = context.getSystemService(NotificationManager::class.java)

    /** 채널 이름을 앱 표시 언어에 맞춘다. 같은 채널을 다시 만들면 이름만 바뀐다. */
    suspend fun followLanguage() = data.settings.map { it.appLanguage }.distinctUntilChanged().collect {
        manager.createNotificationChannels(
            listOf(
                channel(SESSION, R.string.channel_session, NotificationManager.IMPORTANCE_LOW),
                channel(ANSWERS, R.string.channel_answers, NotificationManager.IMPORTANCE_HIGH),
                channel(REMINDERS, R.string.channel_reminders, NotificationManager.IMPORTANCE_HIGH),
                channel(DEVICE, R.string.channel_device, NotificationManager.IMPORTANCE_DEFAULT),
                channel(RECORDING_ALERTS, R.string.channel_recording_alerts, NotificationManager.IMPORTANCE_HIGH),
                channel(MCP, R.string.mcp_title, NotificationManager.IMPORTANCE_LOW),
            ),
        )
    }

    private fun channel(id: String, @StringRes name: Int, importance: Int) =
        NotificationChannel(id, text(name), importance).apply { setShowBadge(id == ANSWERS || id == REMINDERS) }

    /** 녹음하는 동안 떠 있는 알림. 흐른 시간은 시스템이 그린다. */
    fun session(source: Source, waitingForDevice: Boolean, since: Long): Notification = builder(
        SESSION,
        text(
            when {
                waitingForDevice -> R.string.session_waiting
                source == Source.PHONE_MIC -> R.string.session_phone_mic
                else -> R.string.session_omi
            },
        ),
    )
        .setOngoing(true)
        .setOnlyAlertOnce(true)
        .setShowWhen(!waitingForDevice)
        .setUsesChronometer(!waitingForDevice)
        .setWhen(since)
        .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
        .setCategory(NotificationCompat.CATEGORY_SERVICE)
        .build()

    /** 사용자가 녹음을 꺼 둔 동안 떠 있는 알림. */
    fun paused() = manager.notify(
        PAUSED_ID,
        builder(SESSION, text(R.string.notify_paused), text(R.string.paused_hint))
            .setOngoing(true)
            .setAutoCancel(false)
            .setOnlyAlertOnce(true)
            .addAction(0, text(R.string.paused_turn_on), RecordingSwitch.intent(context, on = true))
            .build(),
    )

    fun clearPaused() = manager.cancel(PAUSED_ID)

    /** 꺼 둔 동안 기기의 버튼을 눌렀다. */
    fun pausedTap() = post("notice", builder(DEVICE, text(R.string.notify_paused_tap)).setTimeoutAfter(NOTICE_MS))

    /** SD 녹음을 옮기는 동안 떠 있는 알림. */
    fun sync(progress: Float): Notification = builder(SESSION, text(R.string.notify_sync))
        .setOngoing(true)
        .setOnlyAlertOnce(true)
        .setProgress(100, (progress * 100).toInt(), false)
        .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
        .setCategory(NotificationCompat.CATEGORY_PROGRESS)
        .build()

    /** MCP를 켜 둔 동안 떠 있는 알림. 채널이 따로라 이것만 숨길 수 있다. */
    fun mcp(): Notification = builder(MCP, text(R.string.notify_mcp), text(R.string.notify_mcp_body))
        .setOngoing(true)
        .setOnlyAlertOnce(true)
        .setShowWhen(false)
        .setCategory(NotificationCompat.CATEGORY_SERVICE)
        .build()

    fun updateSync(progress: Float) = manager.notify(SYNC_ID, sync(progress))

    fun updateSession(notification: Notification) = manager.notify(SESSION_ID, notification)

    fun thinking(question: String) = post(THINKING, builder(DEVICE, text(R.string.notify_thinking), question))

    fun answer(question: String, answer: String) {
        manager.cancel(THINKING, 0)
        post(UUID.randomUUID().toString(), builder(ANSWERS, question, answer))
    }

    fun answerFailed() {
        manager.cancel(THINKING, 0)
        post(THINKING, builder(ANSWERS, text(R.string.notify_answer_failed)))
    }

    fun notice(notice: Notice) = post(
        "notice",
        builder(
            DEVICE,
            text(
                when (notice) {
                    Notice.SAVING -> R.string.notify_saving
                    Notice.NOTHING_TO_SAVE -> R.string.notify_nothing_to_save
                    Notice.QUESTION_UNHEARD -> R.string.notify_question_unheard
                },
            ),
        ).setTimeoutAfter(NOTICE_MS),
    )

    fun battery(percent: Int, level: BatteryAlert.Level) = post(
        "battery",
        builder(
            DEVICE,
            text(if (level == BatteryAlert.Level.CRITICAL) R.string.notify_battery_critical else R.string.notify_battery_low),
            text(R.string.notify_battery_body, percent),
        ),
    )

    fun disconnected() = post("link", builder(DEVICE, text(R.string.notify_disconnected), text(R.string.notify_disconnected_body)))
    /** 앱을 열면 답변과 리마인더는 본 것으로 친다. 녹음, 내려받기, 기기 알림은 남는다. */
    fun clearSeen() = manager.activeNotifications
        .filter { it.notification.channelId == ANSWERS || it.notification.channelId == REMINDERS }
        .forEach { manager.cancel(it.tag, it.id) }

    fun silent() = post("silence", builder(DEVICE, text(R.string.notify_silent), text(R.string.notify_silent_body)))
    fun clearSilent() = manager.cancel("silence", 0)

    fun clearDisconnected() = manager.cancel("link", 0)

    /** 뒤에 있어 녹음을 시작하지 못했다. 누르면 앱이 앞으로 오고 녹음이 시작된다. */
    fun tapToRecord(source: Source = Source.OMI) {
        val isPhoneMic = source == Source.PHONE_MIC
        if (isPhoneMic && manager.getNotificationChannel(RECORDING_ALERTS) == null) {
            manager.createNotificationChannel(
                channel(RECORDING_ALERTS, R.string.channel_recording_alerts, NotificationManager.IMPORTANCE_HIGH),
            )
        }
        val body = if (isPhoneMic) {
            R.string.notify_tap_to_record_phone_body
        } else {
            R.string.notify_tap_to_record_body
        }
        val intent = if (isPhoneMic) {
            MainActivity.startSourceIntent(context, WIDGET_SOURCE_PHONE_MIC)
        } else {
            MainActivity.intent(context, Routes.LIVE)
        }
        val channelId = if (isPhoneMic) RECORDING_ALERTS else DEVICE
        val notification = builder(channelId, text(R.string.notify_tap_to_record), text(body))
            .setContentIntent(
                PendingIntent.getActivity(
                    context,
                    if (isPhoneMic) REQ_PHONE_MIC else REQ_LIVE,
                    intent,
                    PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
                ),
            )
        if (isPhoneMic) {
            notification
                .setPriority(NotificationCompat.PRIORITY_HIGH)
                .setCategory(NotificationCompat.CATEGORY_STATUS)
        }
        post(RECORDING, notification)
    }

    fun recordingFailed(source: Source? = null) {
        val notification = builder(DEVICE, text(R.string.notify_recording_failed), text(R.string.notify_open_app))
        if (source == Source.PHONE_MIC) {
            notification.setContentIntent(
                PendingIntent.getActivity(
                    context,
                    REQ_PHONE_MIC,
                    MainActivity.startSourceIntent(context, WIDGET_SOURCE_PHONE_MIC),
                    PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
                ),
            )
        }
        post(RECORDING, notification)
    }
    fun storageFailed() = post(RECORDING, builder(DEVICE, text(R.string.notify_storage_failed), text(R.string.notify_open_app)))
    fun clearRecording() = manager.cancel(RECORDING, 0)

    fun taskDue(task: Task) = post(
        "task",
        builder(REMINDERS, task.title, text(R.string.notify_task_due)).setCategory(NotificationCompat.CATEGORY_REMINDER),
        task.notificationId.toInt(),
    )

    private fun builder(channel: String, title: String, body: String? = null) =
        NotificationCompat.Builder(context, channel)
            .setSmallIcon(R.drawable.ic_mic)
            .setColor(COLOR)
            .setContentTitle(title)
            .setContentText(body)
            .setStyle(body?.let { NotificationCompat.BigTextStyle().bigText(it) })
            .setAutoCancel(true)
            .setContentIntent(
                PendingIntent.getActivity(
                    context,
                    0,
                    context.packageManager.getLaunchIntentForPackage(context.packageName),
                    PendingIntent.FLAG_IMMUTABLE,
                ),
            )

    private fun post(tag: String, builder: NotificationCompat.Builder, id: Int = 0) = manager.notify(tag, id, builder.build())

    private fun text(@StringRes id: Int, vararg args: Any): String {
        val language = data.settings.value.appLanguage
        if (language.isEmpty()) return context.getString(id, *args)
        val config = android.content.res.Configuration(context.resources.configuration)
        config.setLocale(Locale.forLanguageTag(language))
        return context.createConfigurationContext(config).getString(id, *args)
    }

    companion object {
        const val SESSION_ID = 1
        const val SYNC_ID = 2
        private const val PAUSED_ID = 3
        const val MCP_ID = 4

        private const val SESSION = "session"
        private const val ANSWERS = "ai_responses"
        private const val REMINDERS = "task_reminders"
        private const val DEVICE = "device"
        private const val RECORDING_ALERTS = "recording_alerts"
        private const val MCP = "mcp"

        private const val THINKING = "thinking"
        private const val RECORDING = "recording"
        private const val REQ_LIVE = 10
        private const val REQ_PHONE_MIC = 11
        private const val NOTICE_MS = 10_000L
        private const val COLOR = 0xFF6C5CE7.toInt()
    }
}
