package org.libreomi.app.widget

import android.appwidget.AppWidgetManager
import android.content.Context
import android.os.Bundle
import android.view.View
import android.widget.RemoteViews
import org.libreomi.app.R
import org.libreomi.app.ui.Routes
import org.libreomi.app.ui.label
import org.libreomi.app.ui.withLanguage
import uniffi.weft.Source

/** 빠른 녹음 컴팩트 위젯(1×1 / 2×1). 원탭 시작·중지와 현재 입력 소스를 표시한다. */
class QuickRecordWidget : WeftWidgetProvider()

internal fun quickRecordViews(context: Context, state: WidgetState, language: String, options: Bundle): RemoteViews {
    val texts = context.withLanguage(language)
    val width = options.getInt(AppWidgetManager.OPTION_APPWIDGET_MIN_WIDTH, 60)
    val height = options.getInt(AppWidgetManager.OPTION_APPWIDGET_MAX_HEIGHT, 60)
    val layout = quickRecordLayout(width)
    val sourceLabel = texts.getString(state.displayedSource.label())

    if (layout == QuickRecordLayout.WIDE) {
        val views = RemoteViews(context.packageName, R.layout.widget_quick_record_wide)
        views.setTextViewText(R.id.widget_quick_title, texts.getString(state.title()))
        views.setTextViewText(R.id.widget_quick_source, sourceLabel)
        bindRecordButton(context, views, state, texts, includeStateInDescription = false)
        views.setOnClickPendingIntent(R.id.widget_root, openApp(context, Routes.LIVE))
        return views
    }

    val views = RemoteViews(context.packageName, R.layout.widget_quick_record)
    val sourceIcon = if (state.displayedSource == Source.PHONE_MIC) R.drawable.ic_smartphone else R.drawable.ic_bluetooth
    views.setImageViewResource(R.id.widget_quick_source_icon, sourceIcon)
    val showSourceText = quickRecordShowCompactSource(height, context.resources.configuration.fontScale)
    views.setViewVisibility(R.id.widget_quick_source, if (showSourceText) View.VISIBLE else View.GONE)
    views.setTextViewText(R.id.widget_quick_source, sourceLabel)
    bindRecordButton(context, views, state, texts, includeStateInDescription = true)
    views.setOnClickPendingIntent(R.id.widget_root, openApp(context, Routes.LIVE))
    return views
}
