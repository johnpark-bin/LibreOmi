package org.libreomi.app.platform

import android.Manifest
import android.content.ContentUris
import android.content.Context
import android.content.pm.PackageManager
import android.provider.CalendarContract
import java.util.Locale

/** Android `CalendarContract.ACCOUNT_TYPE_LOCAL`와 동일한 상수. JVM 단위 테스트에서도 참조한다. */
const val LOCAL_CALENDAR_ACCOUNT_TYPE = "LOCAL"

/** 기기에 등록된 로컬 캘린더 메타데이터. 화면 표시용 메모리에서만 다룬다. */
data class LocalCalendarInfo(
    val id: String,
    val title: String,
    val sourceName: String,
    val colorArgb: Int,
    val accountType: String = "",
)

/** 계정(`accountName` / `accountType` / 로컬 기기) 단위로 묶인 캘린더 그룹. */
data class CalendarAccountGroup(
    val accountKey: String,
    val accountName: String,
    val accountType: String,
    val isLocalDevice: Boolean,
    val calendars: List<LocalCalendarInfo>,
)

/** 캘린더가 기기 로컬 전용(계정명 없음 또는 `LOCAL` 계정 타입)인지 판정한다. */
fun LocalCalendarInfo.isLocalAccount(): Boolean =
    sourceName.isBlank() || accountType.trim().equals(LOCAL_CALENDAR_ACCOUNT_TYPE, ignoreCase = true)

/**
 * 캘린더 목록을 계정별로 정렬·그룹화한다.
 * 일반 계정을 이름(대소문자 무시)·타입 순으로 먼저 배치하고, 로컬 기기 계정은 마지막에 둔다.
 * 각 계정 내부 캘린더도 표시 이름(비어 있으면 ID) 순으로 정렬한다.
 */
fun groupCalendarsByAccount(calendars: List<LocalCalendarInfo>): List<CalendarAccountGroup> {
    if (calendars.isEmpty()) return emptyList()
    data class GroupKey(val accountKey: String, val accountName: String, val accountType: String, val isLocal: Boolean)
    val grouped = linkedMapOf<GroupKey, MutableList<LocalCalendarInfo>>()
    for (cal in calendars) {
        val name = cal.sourceName.trim()
        val type = cal.accountType.trim()
        val isLocal = name.isBlank() || type.equals(LOCAL_CALENDAR_ACCOUNT_TYPE, ignoreCase = true)
        val key = if (name.isBlank()) {
            GroupKey("local:", "", if (isLocal) LOCAL_CALENDAR_ACCOUNT_TYPE else type, true)
        } else {
            GroupKey("${name.lowercase(Locale.ROOT)}|${type.lowercase(Locale.ROOT)}", name, type, isLocal)
        }
        grouped.getOrPut(key) { mutableListOf() }.add(cal)
    }
    return grouped.entries
        .map { (key, items) ->
            val sortedItems = items.sortedWith(
                compareBy<LocalCalendarInfo> { it.title.ifBlank { it.id }.lowercase(Locale.ROOT) }
                    .thenBy { it.id },
            )
            CalendarAccountGroup(
                accountKey = key.accountKey,
                accountName = key.accountName,
                accountType = key.accountType,
                isLocalDevice = key.isLocal,
                calendars = sortedItems,
            )
        }
        .sortedWith(
            compareBy<CalendarAccountGroup> { it.isLocalDevice }
                .thenBy { it.accountName.isBlank() }
                .thenBy { it.accountName.lowercase(Locale.ROOT) }
                .thenBy { it.accountType.lowercase(Locale.ROOT) }
                .thenBy { it.accountKey },
        )
}

/** 계정 그룹 안에서 현재 선택된 캘린더 개수와 전체 개수를 돌려준다(`N/M`). */
fun calendarGroupSelectionCount(group: CalendarAccountGroup, selectedIds: Set<String>): Pair<Int, Int> =
    group.calendars.count { it.id in selectedIds } to group.calendars.size

/** 계정 그룹 전체 선택/해제 토글. 모두 선택돼 있으면 해제, 하나라도 빠져 있으면 전체 선택한다. */
fun toggleCalendarAccount(current: Set<String>, group: CalendarAccountGroup): Set<String> {
    val ids = group.calendars.mapTo(mutableSetOf()) { it.id }
    if (ids.isEmpty()) return current
    return if (ids.all { it in current }) current - ids else current + ids
}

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
        CalendarContract.Calendars.ACCOUNT_TYPE,
        CalendarContract.Calendars.CALENDAR_COLOR,
    )
    return try {
        val result = mutableListOf<LocalCalendarInfo>()
        context.contentResolver.query(
            CalendarContract.Calendars.CONTENT_URI,
            projection,
            null,
            null,
            "${CalendarContract.Calendars.ACCOUNT_NAME} ASC, ${CalendarContract.Calendars.ACCOUNT_TYPE} ASC, ${CalendarContract.Calendars.CALENDAR_DISPLAY_NAME} ASC",
        )?.use { cursor ->
            val idIdx = cursor.getColumnIndexOrThrow(CalendarContract.Calendars._ID)
            val nameIdx = cursor.getColumnIndexOrThrow(CalendarContract.Calendars.CALENDAR_DISPLAY_NAME)
            val accountIdx = cursor.getColumnIndexOrThrow(CalendarContract.Calendars.ACCOUNT_NAME)
            val accountTypeIdx = cursor.getColumnIndexOrThrow(CalendarContract.Calendars.ACCOUNT_TYPE)
            val colorIdx = cursor.getColumnIndexOrThrow(CalendarContract.Calendars.CALENDAR_COLOR)
            while (cursor.moveToNext()) {
                val id = cursor.getLong(idIdx).toString()
                val title = cursor.getString(nameIdx).orEmpty().trim()
                val source = cursor.getString(accountIdx).orEmpty().trim()
                val accountType = cursor.getString(accountTypeIdx).orEmpty().trim()
                val color = if (cursor.isNull(colorIdx)) 0 else cursor.getInt(colorIdx)
                result.add(LocalCalendarInfo(id, title, source, color, accountType))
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
