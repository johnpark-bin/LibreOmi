package org.libreomi.app.widget

import android.Manifest
import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Bundle
import android.view.View
import android.widget.RemoteViews
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import org.libreomi.app.App
import org.libreomi.app.AppData
import org.libreomi.app.MainActivity
import org.libreomi.app.R
import org.libreomi.app.device.DeviceController
import org.libreomi.app.device.canConnect
import org.libreomi.app.session.RecordingSwitch
import org.libreomi.app.session.SessionController
import org.libreomi.app.ui.Clock
import org.libreomi.app.ui.Routes
import org.libreomi.app.ui.duration
import org.libreomi.app.ui.label
import org.libreomi.app.ui.withLanguage
import uniffi.weft.Source
import uniffi.weft.Topic

/** 홈 화면 위젯 3종(`StatusWidget`, `QueueWidget`, `QuickRecordWidget`). 상태가 바뀌면 앱이 함께 밀어 넣는다. */
class StatusWidgets(
    private val context: Context,
    private val data: AppData,
    session: SessionController,
    device: DeviceController,
) {
    private val state: Flow<WidgetState> = combine(
        combine(session.snapshot, session.problem, session.paused, ::Triple).distinctUntilChanged { a, b ->
            // 조각이 늘 때마다 다시 그리지 않는다.
            a.first?.state == b.first?.state && a.first?.source == b.first?.source && a.second == b.second && a.third == b.third
        },
        device.overview,
        data.watch(Topic.JOBS) { widgetQueueState(queueProgress()) },
        data.settings,
    ) { (snapshot, problem, paused), overview, queue, settings ->
        widgetState(
            snapshot?.state,
            snapshot?.source,
            problem,
            paused,
            overview,
            held = queue.held,
            hasDevice = settings.savedDeviceId.isNotEmpty(),
            allowed = context.canConnect(),
            inputSource = parseWidgetInputSource(settings.widgetInputSource),
            micAllowed = context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED,
            queue = queue,
        )
    }

    suspend fun follow() = combine(state, data.settings.map { it.appLanguage }, ::Pair)
        .distinctUntilChanged()
        .collect { (state, _) -> show(state) }

    /** 위젯을 새로 놓았거나 크기나 언어, 부팅 상태가 바뀌었다. */
    suspend fun refresh() = show(state.first())

    private fun show(state: WidgetState) {
        // 위젯이 없는 기기(일부 태블릿, TV)에서는 관리자가 없다.
        val manager = AppWidgetManager.getInstance(context) ?: return
        val language = data.settings.value.appLanguage
        for (id in manager.getAppWidgetIds(ComponentName(context, StatusWidget::class.java))) {
            val options = manager.getAppWidgetOptions(id)
            manager.updateAppWidget(id, statusViews(context, state, language, options))
        }
        for (id in manager.getAppWidgetIds(ComponentName(context, QueueWidget::class.java))) {
            val options = manager.getAppWidgetOptions(id)
            manager.updateAppWidget(id, queueViews(context, state, language, options))
        }
        for (id in manager.getAppWidgetIds(ComponentName(context, QuickRecordWidget::class.java))) {
            val options = manager.getAppWidgetOptions(id)
            manager.updateAppWidget(id, quickRecordViews(context, state, language, options))
        }
    }
}

/** 시스템이 위젯을 놓거나 크기를 바꾸거나 언어·부팅 방송을 보낼 때 모든 Weft 위젯을 다시 그린다. */
abstract class WeftWidgetProvider : AppWidgetProvider() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action == Intent.ACTION_LOCALE_CHANGED) refresh(context) else super.onReceive(context, intent)
    }

    override fun onUpdate(context: Context, manager: AppWidgetManager, ids: IntArray) = refresh(context)

    override fun onAppWidgetOptionsChanged(context: Context, manager: AppWidgetManager, id: Int, options: Bundle) = refresh(context)

    private fun refresh(context: Context) {
        val graph = (context.applicationContext as App).graph
        val pending = goAsync()
        graph.scope.launch {
            try {
                withTimeoutOrNull(8_000) { graph.widgets.refresh() }
            } finally {
                pending.finish()
            }
        }
    }
}

/** 녹음·상태 위젯. */
class StatusWidget : WeftWidgetProvider()

/** 가로 세 칸이 안 되면 글이 들어갈 자리가 없어 버튼만 남긴다. */
private const val WIDE_DP = 180

private const val REQ_OPEN_LIVE = 0
private const val REQ_OPEN_SD_CARD = 1
private const val REQ_START_PHONE_MIC = 2
private const val REQ_OPEN_QUEUE = 3

/** 상태 아래에 들어가는 줄 수. 글자를 키우면 줄어든다. */
internal fun lines(heightDp: Int, fontScale: Float): Int = when {
    heightDp / fontScale < 72 -> 1
    heightDp / fontScale < 92 -> 2
    else -> 3
}

internal fun statusViews(context: Context, state: WidgetState, language: String, options: Bundle): RemoteViews {
    val texts = context.withLanguage(language)
    val wide = options.getInt(AppWidgetManager.OPTION_APPWIDGET_MIN_WIDTH, 250) >= WIDE_DP
    // 세로로 든 화면의 높이다.
    val height = options.getInt(AppWidgetManager.OPTION_APPWIDGET_MAX_HEIGHT, 60)
    val title = texts.getString(state.title())
    val sourceLabel = texts.getString(state.displayedSource.label())
    val views = RemoteViews(context.packageName, if (wide) R.layout.widget_status else R.layout.widget_button)

    bindRecordButton(context, views, state, texts, includeStateInDescription = !wide)
    views.setOnClickPendingIntent(R.id.widget_root, openApp(context))
    if (!wide) return views

    views.setTextViewText(R.id.widget_title, title)
    views.setTextViewText(R.id.widget_source_badge, sourceLabel)
    views.setContentDescription(
        R.id.widget_source_badge,
        texts.getString(
            if (state.canToggleSource) R.string.widget_source_toggle_cd else R.string.widget_source_locked_cd,
            sourceLabel,
        ),
    )
    views.setOnClickPendingIntent(
        R.id.widget_source_badge,
        if (state.canToggleSource) RecordingSwitch.sourceToggleIntent(context) else openApp(context),
    )

    val queueText = state.takeIf { it.hasQueueActivity }?.let {
        texts.getString(R.string.widget_queue_summary, it.active, it.queued, it.held)
    }
    val backlog = state.backlogSeconds?.let { texts.getString(R.string.storage_pending, texts.resources.duration(it * 1000L)) }
    val device = state.deviceLine(texts)
    // 자리가 모자라도 진행·대기·보류가 있으면 대기열 요약 1줄을 최우선으로 남긴다.
    val shown = statusWidgetLines(state, lines(height, context.resources.configuration.fontScale))
    views.line(R.id.widget_queue, queueText.takeIf { StatusLine.QUEUE in shown })
    views.setTextColor(
        R.id.widget_queue,
        texts.getColor(
            when {
                state.held > 0 -> R.color.widget_warn
                state.hasActiveQueue -> R.color.widget_accent
                else -> R.color.widget_text_quiet
            },
        ),
    )
    views.line(R.id.widget_backlog, backlog.takeIf { StatusLine.BACKLOG in shown })
    views.line(R.id.widget_device, device.takeIf { StatusLine.DEVICE in shown })
    views.setOnClickPendingIntent(R.id.widget_queue, openApp(context, Routes.QUEUE))
    views.setOnClickPendingIntent(R.id.widget_backlog, openApp(context, Routes.SD_CARD))
    return views
}

/** `StatusWidget`과 `QuickRecordWidget`이 동일한 녹음 시작·중지 규칙(특히 `PHONE_MIC` 포그라운드 시작)을 공유한다. */
internal fun bindRecordButton(
    context: Context,
    views: RemoteViews,
    state: WidgetState,
    texts: Context,
    includeStateInDescription: Boolean,
) {
    val button = if (state.button == WidgetState.Button.TURN_OFF) R.id.widget_off else R.id.widget_on
    views.setViewVisibility(R.id.widget_on, if (button == R.id.widget_on) View.VISIBLE else View.GONE)
    views.setViewVisibility(R.id.widget_off, if (button == R.id.widget_off) View.VISIBLE else View.GONE)
    val action = texts.getString(
        when (state.button) {
            WidgetState.Button.TURN_ON -> R.string.paused_turn_on
            WidgetState.Button.TURN_OFF -> R.string.widget_turn_off
            WidgetState.Button.OPEN_APP -> R.string.widget_open
        },
    )
    val description = if (includeStateInDescription) {
        val title = texts.getString(state.title())
        val sourceLabel = texts.getString(state.displayedSource.label())
        "$title. $sourceLabel. $action"
    } else {
        action
    }
    views.setContentDescription(button, description)
    views.setOnClickPendingIntent(
        button,
        when (state.button) {
            WidgetState.Button.TURN_ON -> when (widgetTurnOnAction(state.inputSource)) {
                WidgetTurnOnAction.OPEN_APP_AND_START -> startPhoneMic(context)
                WidgetTurnOnAction.START_IN_BACKGROUND -> RecordingSwitch.intent(context, on = true, source = state.inputSource)
            }
            WidgetState.Button.TURN_OFF -> RecordingSwitch.intent(context, on = false)
            WidgetState.Button.OPEN_APP -> openApp(context)
        },
    )
}

internal fun RemoteViews.line(id: Int, text: String?) {
    setViewVisibility(id, if (text == null) View.GONE else View.VISIBLE)
    setTextViewText(id, text.orEmpty())
}

internal fun WidgetState.title() = when (phase) {
    WidgetState.Phase.LISTENING -> R.string.live_listening
    WidgetState.Phase.STARTING -> R.string.live_starting
    WidgetState.Phase.STOPPING -> R.string.live_stopping
    WidgetState.Phase.WAITING -> R.string.widget_waiting
    WidgetState.Phase.OFF -> R.string.widget_off
    WidgetState.Phase.IDLE -> R.string.live_idle
    WidgetState.Phase.PROBLEM -> R.string.widget_problem
}

private fun WidgetState.deviceLine(texts: Context): String {
    if (phase == WidgetState.Phase.PROBLEM) return texts.getString(R.string.widget_problem_hint)
    if (displayedSource == Source.PHONE_MIC && source == null) {
        return texts.getString(
            if (micAllowed) R.string.widget_source_phone_ready else R.string.widget_source_phone_permission,
        )
    }
    val omi = when {
        !hasDevice -> texts.getString(R.string.widget_no_device).takeIf { source == null }
        connected -> battery?.let { texts.getString(R.string.live_battery, it) } ?: texts.getString(R.string.widget_connected)
        checkedAt != null -> texts.getString(R.string.widget_last_seen, Clock(texts.resources).past(checkedAt))
        else -> texts.getString(R.string.widget_disconnected)
    }
    val microphone = source?.takeIf { it == Source.PHONE_MIC }?.let { texts.getString(it.label()) }
    return listOfNotNull(microphone, omi).joinToString(" · ")
}

internal fun openApp(context: Context, route: String = Routes.LIVE): PendingIntent = PendingIntent.getActivity(
    context,
    // 화면이 다른 것은 요청 번호로 가른다. 덧붙인 값은 같은지 볼 때 치지 않는다.
    when (route) {
        Routes.LIVE -> REQ_OPEN_LIVE
        Routes.SD_CARD -> REQ_OPEN_SD_CARD
        Routes.QUEUE -> REQ_OPEN_QUEUE
        else -> REQ_OPEN_LIVE
    },
    MainActivity.intent(context, route),
    PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
)

private fun startPhoneMic(context: Context): PendingIntent = PendingIntent.getActivity(
    context,
    REQ_START_PHONE_MIC,
    MainActivity.startSourceIntent(context, WIDGET_SOURCE_PHONE_MIC),
    PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
)
