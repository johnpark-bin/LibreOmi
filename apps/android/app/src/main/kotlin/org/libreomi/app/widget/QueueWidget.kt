package org.libreomi.app.widget

import android.appwidget.AppWidgetManager
import android.content.Context
import android.os.Bundle
import android.view.View
import android.widget.RemoteViews
import org.libreomi.app.R
import org.libreomi.app.ui.Routes
import org.libreomi.app.ui.duration
import org.libreomi.app.ui.withLanguage

/** 처리 대기열 전용 위젯. 진행률·ETA·건수·보류 안내만 표시하고 탭 시 대기열 화면으로 이동한다. */
class QueueWidget : WeftWidgetProvider()

internal fun queueViews(context: Context, state: WidgetState, language: String, options: Bundle): RemoteViews {
    val texts = context.withLanguage(language)
    val height = options.getInt(AppWidgetManager.OPTION_APPWIDGET_MAX_HEIGHT, 60)
    val showDetail = lines(height, context.resources.configuration.fontScale) >= 2
    val views = RemoteViews(context.packageName, R.layout.widget_queue)

    val title = texts.getString(R.string.queue_title)
    views.setTextViewText(R.id.widget_queue_title, title)

    val iconRes = when {
        state.hasActiveQueue -> R.drawable.ic_hourglass
        state.held > 0 -> R.drawable.ic_triangle_exclamation_point
        else -> R.drawable.ic_circle_check
    }
    val iconColor = texts.getColor(
        when {
            state.hasActiveQueue -> R.color.widget_accent
            state.held > 0 -> R.color.widget_warn
            else -> R.color.widget_ok
        },
    )
    views.setImageViewResource(R.id.widget_queue_icon, iconRes)
    views.setInt(R.id.widget_queue_icon, "setColorFilter", iconColor)

    val percentText = state.progressPct
        ?.takeIf { state.hasActiveQueue }
        ?.let { texts.getString(R.string.widget_queue_percent, it) }
    views.line(R.id.widget_queue_percent, percentText)

    if (state.hasActiveQueue) {
        views.setViewVisibility(R.id.widget_queue_progress, View.VISIBLE)
        val pct = state.progressPct
        views.setProgressBar(R.id.widget_queue_progress, 100, pct ?: 0, pct == null)
    } else {
        views.setViewVisibility(R.id.widget_queue_progress, View.GONE)
    }

    val countsText = if (state.hasQueueActivity) {
        texts.getString(R.string.widget_queue_summary, state.active, state.queued, state.held)
    } else {
        texts.getString(R.string.queue_empty)
    }
    views.setTextViewText(R.id.widget_queue_counts, countsText)
    views.setTextColor(
        R.id.widget_queue_counts,
        texts.getColor(
            if (!state.hasActiveQueue && state.held > 0) R.color.widget_warn else R.color.widget_text_quiet,
        ),
    )

    val detailText = when {
        state.hasActiveQueue -> buildList {
            add(
                state.etaSeconds?.let {
                    texts.getString(R.string.sd_time_left, texts.resources.duration(it * 1_000L))
                } ?: texts.getString(R.string.queue_eta_calculating),
            )
            if (state.held > 0) add(texts.getString(R.string.queue_held_badge, state.held))
        }.joinToString(" · ")
        state.held > 0 -> texts.getString(R.string.widget_queue_held_hint)
        else -> texts.getString(R.string.queue_empty_hint)
    }
    views.line(R.id.widget_queue_detail, detailText.takeIf { showDetail })
    views.setTextColor(
        R.id.widget_queue_detail,
        texts.getColor(
            if (state.held > 0 && !state.hasActiveQueue) R.color.widget_warn else R.color.widget_text_quiet,
        ),
    )

    val summaryCd = listOfNotNull(title, percentText, countsText, detailText).joinToString(". ")
    views.setContentDescription(R.id.widget_queue_root, summaryCd)
    views.setOnClickPendingIntent(R.id.widget_queue_root, openApp(context, Routes.QUEUE))
    return views
}
