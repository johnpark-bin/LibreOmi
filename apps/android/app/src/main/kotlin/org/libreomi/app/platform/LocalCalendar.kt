package org.libreomi.app.platform

import android.Manifest
import android.content.ContentUris
import android.content.Context
import android.content.pm.PackageManager
import android.provider.CalendarContract

/** 기기에 등록된 로컬 캘린더 메타데이터. 화면 표시용 메모리에서만 다룬다. */
data class LocalCalendarInfo(
    val id: String,
    val title: String,
    val sourceName: String,
    val colorArgb: Int,
)

/** 기기 로컬 캘린더에서 읽은 일정. SQLite·백업·로그·외부 전송에 절대 넣지 않는다. */
data class LocalCalendarEvent(
    val id: String,
    val calendarId: String,
    val title: String,
    val startAt: Long,
    val endAt: Long,
    val allDay: Boolean,
)

fun hasCalendarPermission(context: Context): Boolean =
    context.checkSelfPermission(Manifest.permission.READ_CALENDAR) == PackageManager.PERMISSION_GRANTED

/** 읽기 전용으로 기기의 캘린더 목록을 조회한다. 권한이 없으면 빈 목록을 돌려준다. */
fun queryLocalCalendars(context: Context): List<LocalCalendarInfo> {
    if (!hasCalendarPermission(context)) return emptyList()
    val projection = arrayOf(
        CalendarContract.Calendars._ID,
        CalendarContract.Calendars.CALENDAR_DISPLAY_NAME,
        CalendarContract.Calendars.ACCOUNT_NAME,
        CalendarContract.Calendars.CALENDAR_COLOR,
    )
    return try {
        val result = mutableListOf<LocalCalendarInfo>()
        context.contentResolver.query(
            CalendarContract.Calendars.CONTENT_URI,
            projection,
            null,
            null,
            "${CalendarContract.Calendars.ACCOUNT_NAME} ASC, ${CalendarContract.Calendars.CALENDAR_DISPLAY_NAME} ASC",
        )?.use { cursor ->
            val idIdx = cursor.getColumnIndexOrThrow(CalendarContract.Calendars._ID)
            val nameIdx = cursor.getColumnIndexOrThrow(CalendarContract.Calendars.CALENDAR_DISPLAY_NAME)
            val accountIdx = cursor.getColumnIndexOrThrow(CalendarContract.Calendars.ACCOUNT_NAME)
            val colorIdx = cursor.getColumnIndexOrThrow(CalendarContract.Calendars.CALENDAR_COLOR)
            while (cursor.moveToNext()) {
                val id = cursor.getLong(idIdx).toString()
                val title = cursor.getString(nameIdx).orEmpty().trim()
                val source = cursor.getString(accountIdx).orEmpty().trim()
                val color = if (cursor.isNull(colorIdx)) 0 else cursor.getInt(colorIdx)
                result.add(LocalCalendarInfo(id, title, source, color))
            }
        }
        result
    } catch (_: SecurityException) {
        emptyList()
    }
}

/**
 * `[fromMs, untilMs)` 범위와 겹치는 선택된 로컬 캘린더 일정을 읽기 전용으로 조회한다.
 * 종일 일정은 UTC 자정 기준이라 여유 창을 두고 가져온 뒤 화면 쪽에서 현지 날짜로 거른다.
 */
fun queryLocalCalendarEvents(
    context: Context,
    fromMs: Long,
    untilMs: Long,
    visibleCalendarIds: Set<String>,
): List<LocalCalendarEvent> {
    if (!hasCalendarPermission(context) || visibleCalendarIds.isEmpty() || untilMs <= fromMs) {
        return emptyList()
    }
    val validIds = visibleCalendarIds.mapNotNull { it.trim().toLongOrNull()?.toString() }
    if (validIds.isEmpty()) return emptyList()

    val padMs = 86_400_000L
    val uri = CalendarContract.Instances.CONTENT_URI.buildUpon().apply {
        ContentUris.appendId(this, (fromMs - padMs).coerceAtLeast(0L))
        ContentUris.appendId(this, untilMs + padMs)
    }.build()
    val projection = arrayOf(
        CalendarContract.Instances.EVENT_ID,
        CalendarContract.Instances.CALENDAR_ID,
        CalendarContract.Instances.TITLE,
        CalendarContract.Instances.BEGIN,
        CalendarContract.Instances.END,
        CalendarContract.Instances.ALL_DAY,
    )
    val placeholders = validIds.joinToString(",") { "?" }
    val selection = "${CalendarContract.Instances.CALENDAR_ID} IN ($placeholders)"
    val selectionArgs = validIds.toTypedArray()

    return try {
        val result = mutableListOf<LocalCalendarEvent>()
        context.contentResolver.query(
            uri,
            projection,
            selection,
            selectionArgs,
            "${CalendarContract.Instances.BEGIN} ASC",
        )?.use { cursor ->
            val eventIdIdx = cursor.getColumnIndexOrThrow(CalendarContract.Instances.EVENT_ID)
            val calIdIdx = cursor.getColumnIndexOrThrow(CalendarContract.Instances.CALENDAR_ID)
            val titleIdx = cursor.getColumnIndexOrThrow(CalendarContract.Instances.TITLE)
            val beginIdx = cursor.getColumnIndexOrThrow(CalendarContract.Instances.BEGIN)
            val endIdx = cursor.getColumnIndexOrThrow(CalendarContract.Instances.END)
            val allDayIdx = cursor.getColumnIndexOrThrow(CalendarContract.Instances.ALL_DAY)
            while (cursor.moveToNext()) {
                val eventId = cursor.getLong(eventIdIdx)
                val calId = cursor.getLong(calIdIdx).toString()
                val title = cursor.getString(titleIdx).orEmpty().trim()
                val begin = cursor.getLong(beginIdx)
                val end = cursor.getLong(endIdx).coerceAtLeast(begin)
                val allDay = cursor.getInt(allDayIdx) != 0
                result.add(
                    LocalCalendarEvent(
                        id = "${calId}_${eventId}_${begin}",
                        calendarId = calId,
                        title = title,
                        startAt = begin,
                        endAt = end,
                        allDay = allDay,
                    ),
                )
            }
        }
        result
    } catch (_: SecurityException) {
        emptyList()
    }
}
