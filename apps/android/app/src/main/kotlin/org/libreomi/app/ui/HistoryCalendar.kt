package org.libreomi.app.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Checkbox
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Text
import androidx.compose.material3.TriStateCheckbox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import java.time.DayOfWeek
import java.time.Instant
import java.time.LocalDate
import java.time.YearMonth
import java.time.ZoneId
import java.time.ZoneOffset
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import java.time.format.TextStyle
import java.time.temporal.WeekFields
import java.util.Locale
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.libreomi.app.R
import org.libreomi.app.platform.CalendarAccountGroup
import org.libreomi.app.platform.LocalCalendarEvent
import org.libreomi.app.platform.LocalCalendarInfo
import org.libreomi.app.platform.calendarGroupSelectionCount
import org.libreomi.app.platform.groupCalendarsByAccount
import org.libreomi.app.platform.hasCalendarPermission
import org.libreomi.app.platform.queryLocalCalendarEvents
import org.libreomi.app.platform.queryLocalCalendars
import org.libreomi.app.platform.toggleCalendarAccount
import uniffi.weft.ConversationSummary
import uniffi.weft.DayBucket
import uniffi.weft.Topic

enum class HistoryViewMode {
    LIST,
    CALENDAR,
}

enum class CalendarSpan {
    MONTH,
    WEEK,
}

/** 캘린더 → 대화 상세 왕복 시 보존해야 할 보기 상태 스냅샷. */
data class CalendarViewSnapshot(
    val viewMode: HistoryViewMode = HistoryViewMode.LIST,
    val selectedDateIso: String,
    val span: CalendarSpan = CalendarSpan.MONTH,
    val scrollIndex: Int = 0,
    val scrollOffset: Int = 0,
    val selectedConversationId: String? = null,
)

/** 대화 열기 시 캘린더 상태(보기·월/일·구간·스크롤)를 유지한 채 선택 대화만 갱신한다. */
fun preserveCalendarOnOpenConversation(
    snapshot: CalendarViewSnapshot,
    conversationId: String,
): CalendarViewSnapshot = snapshot.copy(selectedConversationId = conversationId)

/**
 * 대화 상세에서 복귀(1패인 뒤로 가기 또는 2패인 선택 유지)할 때의 캘린더 상태.
 * 1패인은 선택 강조만 풀고 보기·월/일·구간·스크롤을 그대로 복원하며, 2패인은 선택 대화도 유지한다.
 */
fun resolveCalendarReturnState(
    saved: CalendarViewSnapshot,
    isTwoPane: Boolean,
): CalendarViewSnapshot = if (isTwoPane) saved else saved.copy(selectedConversationId = null)

/** 캘린더 범위별 대화 목록 메모리 캐시(복귀 첫 프레임 스크롤 클램핑 방지). */
data class CalendarConversationsCache(
    val range: Pair<Long, Long>,
    val items: List<ConversationSummary>,
)

/** 캘린더 범위별 로컬 일정 메모리 캐시(DB·백업·로그 미저장, 권한 해제 시 즉시 폐기). */
data class CalendarEventsCache(
    val range: Pair<Long, Long>,
    val visibleIds: Set<String>,
    val events: List<LocalCalendarEvent>,
)

/** 중복 계정명이 있을 때만 계정 타입을 덧붙여 구분 가능한 헤더 이름을 돌려준다. */
fun formatCalendarAccountHeader(
    group: CalendarAccountGroup,
    localLabel: String,
    duplicateNames: Set<String>,
): String {
    if (group.accountName.isBlank()) return localLabel
    return if (group.accountName.lowercase(Locale.ROOT) in duplicateNames && group.accountType.isNotBlank()) {
        "${group.accountName} (${group.accountType})"
    } else {
        group.accountName
    }
}

/** 날짜의 `[자정, 다음 날 자정)` 밀리초 범위. */
fun dayRangeMs(date: LocalDate, zone: ZoneId = ZoneId.systemDefault()): Pair<Long, Long> {
    val start = date.atStartOfDay(zone).toInstant().toEpochMilli()
    val end = date.plusDays(1).atStartOfDay(zone).toInstant().toEpochMilli()
    return start to end
}

/** 월의 `[1일 자정, 다음 달 1일 자정)` 밀리초 범위. */
fun monthRangeMs(month: YearMonth, zone: ZoneId = ZoneId.systemDefault()): Pair<Long, Long> {
    val start = month.atDay(1).atStartOfDay(zone).toInstant().toEpochMilli()
    val end = month.plusMonths(1).atDay(1).atStartOfDay(zone).toInstant().toEpochMilli()
    return start to end
}

/** `date`가 속한 주의 시작일. */
fun weekStartOf(date: LocalDate, firstDay: DayOfWeek = DayOfWeek.SUNDAY): LocalDate {
    val diff = (date.dayOfWeek.value - firstDay.value + 7) % 7
    return date.minusDays(diff.toLong())
}

/** `date`가 속한 주의 7일 목록. */
fun weekDaysOf(date: LocalDate, firstDay: DayOfWeek = DayOfWeek.SUNDAY): List<LocalDate> {
    val start = weekStartOf(date, firstDay)
    return (0L..6L).map { start.plusDays(it) }
}

/** 모든 월을 고정 6주 × 7열(42칸)로 채워 이전 달 말일·다음 달 초일을 포함한다. */
fun monthGridDays(month: YearMonth, firstDay: DayOfWeek = DayOfWeek.SUNDAY): List<LocalDate> {
    val first = month.atDay(1)
    val leading = (first.dayOfWeek.value - firstDay.value + 7) % 7
    val start = first.minusDays(leading.toLong())
    return (0L until 42L).map { start.plusDays(it) }
}

/** 인접 월 1일은 `M/1` 형식으로 표시해 월 전환 지점을 한눈에 드러낸다. */
fun calendarDayLabel(day: LocalDate, inMonth: Boolean): String =
    if (!inMonth && day.dayOfMonth == 1) "${day.monthValue}/1" else "${day.dayOfMonth}"

/** 격자 날짜별로 겹치는 대화(자정 넘김 포함) 건수·총 길이를 DST 안전하게 집계한다. */
fun dayStatsFromConversations(
    days: List<LocalDate>,
    conversations: List<ConversationSummary>,
    zone: ZoneId = ZoneId.systemDefault(),
): Map<LocalDate, Pair<Int, Long>> = days.associateWith { day ->
    val (dayStart, dayEnd) = dayRangeMs(day, zone)
    val matching = conversations.filter { conv ->
        val end = conv.createdAt + conv.durationMs.coerceAtLeast(0L)
        if (end == conv.createdAt) {
            conv.createdAt in dayStart until dayEnd
        } else {
            conv.createdAt < dayEnd && end > dayStart
        }
    }
    matching.size to matching.sumOf { it.durationMs.coerceAtLeast(0L) }
}

/** 아젠다 카드용 짧은 시각 범위(`HH:mm–HH:mm`, 자정 넘김 시 `M/d HH:mm–M/d HH:mm`). */
fun formatAgendaTimeSpan(
    startMs: Long,
    endMs: Long,
    zone: ZoneId = ZoneId.systemDefault(),
): String {
    val safeEnd = endMs.coerceAtLeast(startMs)
    val s = Instant.ofEpochMilli(startMs).atZone(zone)
    val e = Instant.ofEpochMilli(safeEnd).atZone(zone)
    val hm = DateTimeFormatter.ofPattern("HH:mm", Locale.ROOT)
    return if (s.toLocalDate() == e.toLocalDate()) {
        "${s.format(hm)}–${e.format(hm)}"
    } else {
        "${s.monthValue}/${s.dayOfMonth} ${s.format(hm)}–${e.monthValue}/${e.dayOfMonth} ${e.format(hm)}"
    }
}

/** `DayBucket.day`(`YYYY-MM-DD`)를 `LocalDate` 키 맵으로 바꾼다. */
fun dayBucketsByDate(buckets: List<DayBucket>): Map<LocalDate, DayBucket> = buildMap {
    for (bucket in buckets) {
        runCatching { LocalDate.parse(bucket.day) }.getOrNull()?.let { put(it, bucket) }
    }
}

/** 정오 시각 기준 시간대 오프셋(분). DST 경계에서도 날짜 기준이 안정적이다. */
fun tzOffsetMinutesFor(date: LocalDate, zone: ZoneId = ZoneId.systemDefault()): Int =
    date.atTime(12, 0).atZone(zone).offset.totalSeconds / 60

/** 로컬 캘린더 일정이 해당 현지 날짜와 겹치는지 판정한다. */
fun localCalendarEventOverlapsDay(
    event: LocalCalendarEvent,
    day: LocalDate,
    zone: ZoneId = ZoneId.systemDefault(),
): Boolean {
    if (event.allDay) {
        val startDate = Instant.ofEpochMilli(event.startAt).atZone(ZoneOffset.UTC).toLocalDate()
        val rawEndDate = Instant.ofEpochMilli(event.endAt).atZone(ZoneOffset.UTC).toLocalDate()
        val endDate = if (rawEndDate.isAfter(startDate)) rawEndDate else startDate.plusDays(1)
        return !day.isBefore(startDate) && day.isBefore(endDate)
    }
    val (dayStart, dayEnd) = dayRangeMs(day, zone)
    val effectiveEnd = if (event.endAt > event.startAt) event.endAt else event.startAt + 1L
    return event.startAt < dayEnd && effectiveEnd > dayStart
}

/** 선택된 날짜의 타임라인 항목. */
sealed interface DayTimelineEntry {
    val sortMs: Long

    data class CalendarEntry(val event: LocalCalendarEvent, override val sortMs: Long) : DayTimelineEntry
    data class ConversationEntry(val conversation: ConversationSummary, override val sortMs: Long) : DayTimelineEntry
}

/** 로컬 일정(종일 우선)과 Weft 대화를 시간순으로 합친다. */
fun mergeDayTimeline(
    conversations: List<ConversationSummary>,
    events: List<LocalCalendarEvent>,
    day: LocalDate,
    zone: ZoneId = ZoneId.systemDefault(),
): List<DayTimelineEntry> {
    val (dayStart, _) = dayRangeMs(day, zone)
    val calendarEntries = events
        .filter { localCalendarEventOverlapsDay(it, day, zone) }
        .map { event ->
            val sort = if (event.allDay) dayStart - 1L else maxOf(event.startAt, dayStart)
            DayTimelineEntry.CalendarEntry(event, sort)
        }
    val conversationEntries = conversations.map { conv ->
        DayTimelineEntry.ConversationEntry(conv, maxOf(conv.createdAt, dayStart))
    }
    return (calendarEntries + conversationEntries).sortedWith(
        compareBy<DayTimelineEntry> { it.sortMs }
            .thenBy {
                when (it) {
                    is DayTimelineEntry.CalendarEntry -> if (it.event.allDay) 0 else 1
                    is DayTimelineEntry.ConversationEntry -> 2
                }
            },
    )
}

@Composable
fun HistoryCalendarView(
    selectedDate: LocalDate,
    onSelectDate: (LocalDate) -> Unit,
    calendarColors: Map<String, Int>,
    selectedConversationId: String? = null,
    listState: LazyListState = rememberLazyListState(),
    cachedConversations: CalendarConversationsCache? = null,
    onCacheConversations: (CalendarConversationsCache) -> Unit = {},
    cachedEvents: CalendarEventsCache? = null,
    onCacheEvents: (CalendarEventsCache) -> Unit = {},
    onOpenConversation: ((String) -> Unit)? = null,
) {
    val ui = LocalUi.current
    val context = LocalContext.current
    val resources = LocalResources.current
    val locale = resources.shownLocale
    val zone = remember { ZoneId.systemDefault() }
    val firstDay = remember(locale) { WeekFields.of(locale).firstDayOfWeek }
    val settings by ui.data.settings.collectAsStateWithLifecycle()

    var span by rememberSaveable { mutableStateOf(CalendarSpan.MONTH) }
    val currentMonth = YearMonth.from(selectedDate)
    val gridDays = remember(span, currentMonth, selectedDate, firstDay) {
        if (span == CalendarSpan.MONTH) monthGridDays(currentMonth, firstDay) else weekDaysOf(selectedDate, firstDay)
    }
    val (gridStartMs, gridEndMs) = remember(gridDays, zone) {
        dayRangeMs(gridDays.first(), zone).first to dayRangeMs(gridDays.last(), zone).second
    }
    val gridRange = remember(gridStartMs, gridEndMs) { gridStartMs to gridEndMs }
    val initialConversations = remember(gridRange, cachedConversations) {
        if (cachedConversations?.range == gridRange) cachedConversations.items else emptyList()
    }
    val (dayStartMs, dayEndMs) = remember(selectedDate, zone) { dayRangeMs(selectedDate, zone) }
    val gridConversations by produceState(initialConversations, gridRange) {
        if (cachedConversations?.range == gridRange) value = cachedConversations.items
        ui.data.watch(Topic.CONVERSATIONS) {
            conversationsInRange(gridRange.first, gridRange.second)
        }.collect {
            onCacheConversations(CalendarConversationsCache(gridRange, it))
            value = it
        }
    }
    val dayStats = remember(gridDays, gridConversations, zone) {
        dayStatsFromConversations(gridDays, gridConversations, zone)
    }
    val dayConversations = remember(gridConversations, dayStartMs, dayEndMs) {
        gridConversations.filter { conv ->
            val end = conv.createdAt + conv.durationMs.coerceAtLeast(0L)
            if (end == conv.createdAt) {
                conv.createdAt in dayStartMs until dayEndMs
            } else {
                conv.createdAt < dayEndMs && end > dayStartMs
            }
        }
    }
    val visibleIds = remember(settings.visibleCalendarIds) { settings.visibleCalendarIds.toSet() }
    val permissionGranted = rememberOnResume { hasCalendarPermission(context) }

    // 로컬 캘린더 일정은 메모리에서만 조회하며 DB·백업·로그에 남기지 않는다.
    val matchingCachedEvents = if (
        permissionGranted &&
        visibleIds.isNotEmpty() &&
        cachedEvents?.range == gridRange &&
        cachedEvents.visibleIds == visibleIds
    ) {
        cachedEvents.events
    } else {
        emptyList()
    }
    var gridEvents by remember(permissionGranted, visibleIds, gridRange) {
        mutableStateOf(matchingCachedEvents)
    }
    LaunchedEffect(permissionGranted, visibleIds, gridRange) {
        val loaded = if (permissionGranted && visibleIds.isNotEmpty()) {
            withContext(Dispatchers.IO) {
                queryLocalCalendarEvents(context, gridRange.first, gridRange.second, visibleIds)
            }
        } else {
            emptyList()
        }
        onCacheEvents(CalendarEventsCache(gridRange, visibleIds, loaded))
        gridEvents = loaded
    }
    val eventCountsByDate = remember(gridDays, gridEvents, zone) {
        gridDays.associateWith { d -> gridEvents.count { localCalendarEventOverlapsDay(it, d, zone) } }
    }
    val dayEvents = remember(gridEvents, selectedDate, zone) {
        gridEvents.filter { localCalendarEventOverlapsDay(it, selectedDate, zone) }
    }

    val timeline = remember(dayConversations, dayEvents, selectedDate, zone) {
        mergeDayTimeline(dayConversations, dayEvents, selectedDate, zone)
    }

    val spanTitle = remember(span, currentMonth, gridDays, locale) {
        if (span == CalendarSpan.MONTH) {
            val pattern = if (locale.language == "ko") "yyyy년 M월" else "MMMM yyyy"
            currentMonth.format(DateTimeFormatter.ofPattern(pattern, locale))
        } else {
            val fmt = DateTimeFormatter.ofLocalizedDate(FormatStyle.MEDIUM).withLocale(locale)
            "${gridDays.first().format(fmt)} – ${gridDays.last().format(fmt)}"
        }
    }
    val weekdayLabels = remember(firstDay, locale) {
        (0..6).map { firstDay.plus(it.toLong()).getDisplayName(TextStyle.SHORT, locale) }
    }
    val today = rememberOnResume { LocalDate.now() }
    val dayHeader = remember(selectedDate, locale) {
        selectedDate.format(DateTimeFormatter.ofLocalizedDate(FormatStyle.MEDIUM).withLocale(locale))
    }
    val selectedStat = dayStats[selectedDate] ?: (0 to 0L)

    LazyColumn(
        Modifier.fillMaxSize(),
        state = listState,
        contentPadding = PaddingValues(horizontal = Space.l, vertical = Space.s),
        verticalArrangement = Arrangement.spacedBy(Space.s),
    ) {
        item("controls") {
            Column(verticalArrangement = Arrangement.spacedBy(Space.s)) {
                Row(
                    Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(Space.xs),
                ) {
                    IconAction(R.drawable.ic_chevron_left, R.string.calendar_prev) {
                        onSelectDate(if (span == CalendarSpan.MONTH) selectedDate.minusMonths(1) else selectedDate.minusWeeks(1))
                    }
                    Box(Modifier.weight(1f), contentAlignment = Alignment.Center) {
                        CappedText {
                            Text(
                                spanTitle,
                                style = if (span == CalendarSpan.MONTH) MaterialTheme.typography.titleMedium else MaterialTheme.typography.bodyMedium,
                                textAlign = TextAlign.Center,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                    IconAction(R.drawable.ic_chevron_right, R.string.calendar_next) {
                        onSelectDate(if (span == CalendarSpan.MONTH) selectedDate.plusMonths(1) else selectedDate.plusWeeks(1))
                    }
                    CappedText {
                        TextAction(R.string.calendar_today) { onSelectDate(today) }
                    }
                }
                val segColors = SegmentedButtonDefaults.colors(
                    activeContainerColor = MaterialTheme.colorScheme.primaryContainer,
                    activeContentColor = MaterialTheme.colorScheme.onPrimaryContainer,
                )
                SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                    SegmentedButton(
                        selected = span == CalendarSpan.MONTH,
                        onClick = { span = CalendarSpan.MONTH },
                        shape = SegmentedButtonDefaults.itemShape(0, 2),
                        colors = segColors,
                    ) { Text(stringResource(R.string.calendar_span_month)) }
                    SegmentedButton(
                        selected = span == CalendarSpan.WEEK,
                        onClick = { span = CalendarSpan.WEEK },
                        shape = SegmentedButtonDefaults.itemShape(1, 2),
                        colors = segColors,
                    ) { Text(stringResource(R.string.calendar_span_week)) }
                }
            }
        }
        item("grid") {
            AppCard(color = MaterialTheme.colorScheme.calendarGridContainer) {
                Column(Modifier.padding(Space.s), verticalArrangement = Arrangement.spacedBy(Space.xs)) {
                    Row(Modifier.fillMaxWidth()) {
                        for (label in weekdayLabels) {
                            Box(Modifier.weight(1f), contentAlignment = Alignment.Center) {
                                CappedText {
                                    Text(
                                        label,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        style = MaterialTheme.typography.bodyMedium,
                                        textAlign = TextAlign.Center,
                                        maxLines = 1,
                                    )
                                }
                            }
                        }
                    }
                    for (week in gridDays.chunked(7)) {
                        Row(
                            Modifier.fillMaxWidth().height(IntrinsicSize.Min),
                            horizontalArrangement = Arrangement.spacedBy(Space.xs),
                        ) {
                            for (day in week) {
                                val inMonth = span == CalendarSpan.WEEK || YearMonth.from(day) == currentMonth
                                CalendarDayCell(
                                    day = day,
                                    inMonth = inMonth,
                                    selected = day == selectedDate,
                                    isToday = day == today,
                                    conversationCount = dayStats[day]?.first ?: 0,
                                    eventCount = eventCountsByDate[day] ?: 0,
                                    modifier = Modifier.weight(1f).fillMaxHeight(),
                                ) { onSelectDate(day) }
                            }
                        }
                    }
                    CalendarLegend(visibleIds.size)
                }
            }
        }
        item("day_header") {
            Column(Modifier.padding(top = Space.xs), verticalArrangement = Arrangement.spacedBy(Space.hair)) {
                Heading(dayHeader)
                if (selectedStat.first > 0) {
                    Hint(
                        stringResource(
                            R.string.calendar_day_summary,
                            selectedStat.first,
                            TimeFormats.formatDurationCompact(selectedStat.second),
                        ),
                    )
                }
            }
        }
        if (timeline.isEmpty()) {
            item("empty") {
                AppCard {
                    Column(
                        Modifier.fillMaxWidth().padding(Space.l),
                        verticalArrangement = Arrangement.spacedBy(Space.xs),
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        Text(stringResource(R.string.calendar_day_empty), style = MaterialTheme.typography.titleMedium)
                        Hint(stringResource(R.string.calendar_day_empty_hint))
                    }
                }
            }
        } else {
            items(
                timeline,
                key = { entry ->
                    when (entry) {
                        is DayTimelineEntry.CalendarEntry -> "ev_${entry.event.id}"
                        is DayTimelineEntry.ConversationEntry -> "cv_${entry.conversation.id}"
                    }
                },
            ) { entry ->
                when (entry) {
                    is DayTimelineEntry.CalendarEntry -> {
                        CalendarEventCard(
                            event = entry.event,
                            colorArgb = calendarColors[entry.event.calendarId],
                            zone = zone,
                        )
                    }
                    is DayTimelineEntry.ConversationEntry -> {
                        val conv = entry.conversation
                        val highlighted = conv.id == selectedConversationId
                        val scheme = MaterialTheme.colorScheme
                        val secondaryColor = if (highlighted) scheme.onPrimaryContainer else scheme.onSurfaceVariant
                        val open = {
                            if (onOpenConversation != null) {
                                onOpenConversation(conv.id)
                            } else {
                                ui.go(Routes.conversation(conv.id))
                            }
                        }
                        AppCard(color = if (highlighted) scheme.primaryContainer else scheme.surfaceContainer) {
                            Column(
                                Modifier
                                    .semantics { if (highlighted) selected = true }
                                    .clickable(onClick = open)
                                    .fillMaxWidth()
                                    .padding(Space.l),
                                verticalArrangement = Arrangement.spacedBy(Space.xs),
                            ) {
                                Text(
                                    conv.title.ifBlank { stringResource(R.string.untitled) },
                                    style = MaterialTheme.typography.titleMedium,
                                )
                                conversationListSecondaryText(conv)?.let { secondary ->
                                    Text(
                                        secondary,
                                        color = secondaryColor,
                                        style = MaterialTheme.typography.bodyMedium,
                                        maxLines = 2,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                                Hint(
                                    listOfNotNull(
                                        formatAgendaTimeSpan(conv.createdAt, conv.createdAt + conv.durationMs.coerceAtLeast(0L), zone),
                                        TimeFormats.formatDurationCompact(conv.durationMs),
                                        conv.source?.let { stringResource(it.label()) },
                                        if (conv.fragment) stringResource(R.string.fragment_label) else null,
                                    ).joinToString(" · "),
                                    color = secondaryColor,
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun CalendarLegend(shownCalendarsCount: Int) {
    val scheme = MaterialTheme.colorScheme
    Column(
        Modifier.fillMaxWidth().padding(top = Space.xs, start = Space.hair, end = Space.hair),
        verticalArrangement = Arrangement.spacedBy(Space.xs),
    ) {
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(Space.m),
            verticalArrangement = Arrangement.spacedBy(Space.xs),
        ) {
            CalendarLegendItem(label = stringResource(R.string.calendar_legend_recordings)) {
                Box(Modifier.size(10.dp).background(scheme.primary, CircleShape))
            }
            CalendarLegendItem(label = stringResource(R.string.calendar_legend_events)) {
                Box(Modifier.size(10.dp).background(scheme.ok, CircleShape))
            }
            CalendarLegendItem(label = stringResource(R.string.calendar_today)) {
                Box(Modifier.size(10.dp).border(BorderStroke(2.dp, scheme.todayRing), CircleShape))
            }
        }
        CappedText {
            Hint(stringResource(R.string.calendar_legend_calendars_shown, shownCalendarsCount))
        }
    }
}

@Composable
private fun CalendarLegendItem(
    label: String,
    swatch: @Composable () -> Unit,
) {
    Row(
        modifier = Modifier.semantics(mergeDescendants = true) {},
        horizontalArrangement = Arrangement.spacedBy(Space.xs),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        swatch()
        CappedText {
            Hint(label)
        }
    }
}

@Composable
private fun CalendarDayCell(
    day: LocalDate,
    inMonth: Boolean,
    selected: Boolean,
    isToday: Boolean,
    conversationCount: Int,
    eventCount: Int,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val todayTag = if (isToday) stringResource(R.string.calendar_day_today_tag) else ""
    val adjTag = if (!inMonth) stringResource(R.string.calendar_day_adjacent_tag) else ""
    val cd = stringResource(R.string.calendar_day_full_cd, day.toString(), todayTag, adjTag, conversationCount, eventCount)
    val bg = when {
        selected -> scheme.primaryContainer
        inMonth -> scheme.calendarInMonth
        else -> scheme.calendarOutOfMonth
    }
    val fg = when {
        selected -> scheme.onPrimaryContainer
        inMonth -> scheme.onSurface
        else -> scheme.onSurfaceVariant
    }
    val ringModifier = when {
        isToday -> Modifier.border(BorderStroke(2.dp, scheme.todayRing), MaterialTheme.shapes.small)
        selected -> Modifier.border(BorderStroke(2.dp, scheme.primary), MaterialTheme.shapes.small)
        else -> Modifier
    }
    Column(
        modifier
            .heightIn(min = Sizes.touch)
            .clip(MaterialTheme.shapes.small)
            .background(bg)
            .then(ringModifier)
            .clickable(onClick = onClick)
            .semantics {
                this.selected = selected
                contentDescription = cd
            }
            .padding(vertical = Space.xs, horizontal = Space.hair),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Top,
    ) {
        CappedText {
            Text(
                calendarDayLabel(day, inMonth),
                color = fg,
                style = MaterialTheme.typography.bodyMedium,
                maxLines = 1,
            )
        }
        Row(
            Modifier.padding(top = Space.hair).heightIn(min = 18.dp),
            horizontalArrangement = Arrangement.spacedBy(Space.hair),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (conversationCount > 0) {
                val badgeBg = if (inMonth || selected) scheme.primary else scheme.calendarBadgeMuted
                val badgeFg = if (inMonth || selected) scheme.onPrimary else scheme.onCalendarBadgeMuted
                Box(
                    Modifier.defaultMinSize(minWidth = 20.dp, minHeight = 18.dp).clip(CircleShape)
                        .background(badgeBg).padding(horizontal = Space.xs, vertical = 1.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    CappedText {
                        Text(
                            "$conversationCount",
                            color = badgeFg,
                            style = MaterialTheme.typography.labelSmall,
                            maxLines = 1,
                        )
                    }
                }
            }
            if (eventCount > 0) {
                val badgeBg = if (inMonth || selected) scheme.ok else scheme.calendarBadgeMuted
                val badgeFg = if (inMonth || selected) scheme.onOk else scheme.onCalendarBadgeMuted
                Box(
                    Modifier.defaultMinSize(minWidth = 20.dp, minHeight = 18.dp).clip(CircleShape)
                        .background(badgeBg).padding(horizontal = Space.xs, vertical = 1.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    CappedText {
                        Text(
                            "$eventCount",
                            color = badgeFg,
                            style = MaterialTheme.typography.labelSmall,
                            maxLines = 1,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun CalendarEventCard(
    event: LocalCalendarEvent,
    colorArgb: Int?,
    zone: ZoneId,
) {
    val scheme = MaterialTheme.colorScheme
    val dotColor = if (colorArgb != null && colorArgb != 0) Color(colorArgb) else scheme.tertiary
    val timeText = if (event.allDay) {
        stringResource(R.string.calendar_all_day)
    } else {
        val safeEnd = event.endAt.coerceAtLeast(event.startAt)
        val durMs = safeEnd - event.startAt
        val spanText = formatAgendaTimeSpan(event.startAt, safeEnd, zone)
        if (durMs > 0L) "$spanText · ${TimeFormats.formatDurationCompact(durMs)}" else spanText
    }
    AppCard(color = scheme.surfaceContainerLow) {
        Row(
            Modifier.fillMaxWidth().padding(Space.l),
            horizontalArrangement = Arrangement.spacedBy(Space.m),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(Modifier.size(10.dp).background(dotColor, CircleShape))
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(Space.hair)) {
                Text(
                    event.title.ifBlank { stringResource(R.string.calendar_untitled_event) },
                    style = MaterialTheme.typography.titleMedium,
                )
                Hint(listOf(stringResource(R.string.calendar_event_badge), timeText).joinToString(" · "))
            }
        }
    }
}

@Composable
fun CalendarCheckboxList(
    calendars: List<LocalCalendarInfo>,
    selectedIds: Set<String>,
    onToggle: (id: String, checked: Boolean) -> Unit,
    onToggleGroup: ((nextSelectedIds: Set<String>) -> Unit)? = null,
) {
    val groups = remember(calendars) { groupCalendarsByAccount(calendars) }
    val duplicateNames = remember(groups) {
        groups
            .filter { it.accountName.isNotBlank() }
            .groupingBy { it.accountName.lowercase(Locale.ROOT) }
            .eachCount()
            .filterValues { it > 1 }
            .keys
    }
    val localLabel = stringResource(R.string.calendar_account_local)
    Column(verticalArrangement = Arrangement.spacedBy(Space.s)) {
        for (group in groups) {
            val (selectedCount, totalCount) = calendarGroupSelectionCount(group, selectedIds)
            val toggleState = when {
                totalCount > 0 && selectedCount == totalCount -> ToggleableState.On
                selectedCount > 0 -> ToggleableState.Indeterminate
                else -> ToggleableState.Off
            }
            val headerTitle = formatCalendarAccountHeader(group, localLabel, duplicateNames)
            val headerToggleCd = stringResource(
                R.string.calendar_account_toggle_cd,
                headerTitle,
                selectedCount,
                totalCount,
            )
            val handleGroupToggle = {
                val next = toggleCalendarAccount(selectedIds, group)
                if (onToggleGroup != null) {
                    onToggleGroup(next)
                } else {
                    val selectAll = next.size > selectedIds.size
                    for (calendar in group.calendars) {
                        val isChecked = calendar.id in selectedIds
                        if (isChecked != selectAll) onToggle(calendar.id, selectAll)
                    }
                }
            }
            Column(verticalArrangement = Arrangement.spacedBy(Space.hair)) {
                Row(
                    Modifier
                        .fillMaxWidth()
                        .heightIn(min = Sizes.touch)
                        .clip(MaterialTheme.shapes.small)
                        .background(MaterialTheme.colorScheme.surfaceContainerHigh)
                        .toggleable(
                            value = toggleState == ToggleableState.On,
                            role = Role.Checkbox,
                            onValueChange = { handleGroupToggle() },
                        )
                        .semantics { contentDescription = headerToggleCd }
                        .padding(horizontal = Space.s),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(Space.s),
                ) {
                    TriStateCheckbox(state = toggleState, onClick = null)
                    Text(
                        headerTitle,
                        Modifier.weight(1f).semantics { heading() },
                        style = MaterialTheme.typography.titleSmall,
                        color = MaterialTheme.colorScheme.primary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        stringResource(R.string.calendar_account_count, selectedCount, totalCount),
                        style = MaterialTheme.typography.bodyMedium.copy(fontFeatureSettings = "tnum"),
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                    )
                }
                for (calendar in group.calendars) {
                    val checked = calendar.id in selectedIds
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .heightIn(min = Sizes.touch)
                            .toggleable(checked, role = Role.Checkbox) { next ->
                                onToggle(calendar.id, next)
                            }
                            .padding(start = Space.l, end = Space.s),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(Space.s),
                    ) {
                        Checkbox(checked, onCheckedChange = null)
                        Box(
                            Modifier.size(10.dp).background(
                                if (calendar.colorArgb != 0) Color(calendar.colorArgb) else MaterialTheme.colorScheme.tertiary,
                                CircleShape,
                            ),
                        )
                        Text(
                            calendar.title.ifBlank { calendar.id },
                            Modifier.weight(1f),
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
        }
    }
}

@Composable
fun CalendarFilterDialog(
    calendars: List<LocalCalendarInfo>,
    permissionGranted: Boolean,
    visibleIds: Set<String>,
    onRequestPermission: () -> Unit,
    onSave: (Set<String>) -> Unit,
    onDismiss: () -> Unit,
) {
    var draft by remember(visibleIds) { mutableStateOf(visibleIds) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.calendar_filter_title)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(Space.m)) {
                if (!permissionGranted) {
                    Text(stringResource(R.string.calendar_filter_permission_body))
                    Hint(stringResource(R.string.calendar_filter_privacy_note))
                } else {
                    Hint(stringResource(R.string.calendar_filter_privacy_note))
                    if (calendars.isEmpty()) {
                        Hint(stringResource(R.string.calendar_filter_empty))
                    } else {
                        CalendarCheckboxList(
                            calendars = calendars,
                            selectedIds = draft,
                            onToggle = { id, next ->
                                draft = toggleCalendarId(draft, id, next)
                            },
                            onToggleGroup = { next ->
                                draft = next
                            },
                        )
                    }
                }
            }
        },
        dismissButton = {
            Row {
                if (permissionGranted && draft.isNotEmpty()) {
                    TextAction(R.string.calendar_filter_clear) { draft = emptySet() }
                }
                TextAction(R.string.common_cancel, onClick = onDismiss)
            }
        },
        confirmButton = {
            if (!permissionGranted) {
                TextAction(R.string.calendar_filter_allow) {
                    onDismiss()
                    onRequestPermission()
                }
            } else {
                TextAction(R.string.common_save) {
                    onDismiss()
                    onSave(draft)
                }
            }
        },
    )
}
