package org.libreomi.app.ui

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.libreomi.app.R
import org.libreomi.app.platform.LocalCalendarInfo
import org.libreomi.app.platform.hasCalendarPermission
import org.libreomi.app.platform.queryLocalCalendars
import uniffi.weft.Settings

/** 체크박스 토글 결과 집합을 계산한다. */
fun toggleCalendarId(current: Set<String>, id: String, checked: Boolean): Set<String> =
    if (checked) current + id else current - id

/** 설정 목록에 보일 로컬 캘린더 요약 문구. */
@Composable
fun calendarSettingsSummaryText(settings: Settings, permissionGranted: Boolean): String = when {
    !permissionGranted -> stringResource(R.string.calendar_settings_summary_denied)
    settings.useCalendarContextForSummary ->
        stringResource(R.string.calendar_settings_summary_with_context, settings.visibleCalendarIds.size)
    else -> stringResource(R.string.calendar_settings_summary_count, settings.visibleCalendarIds.size)
}

/** 전용 로컬 캘린더 설정 화면(`READ_CALENDAR` 권한, 표시 캘린더 선택, 요약 맥락 토글). */
@Composable
fun CalendarSettingsScreen() {
    val ui = LocalUi.current
    val context = LocalContext.current
    val settings by ui.data.settings.collectAsStateWithLifecycle()
    val permissionGranted = rememberOnResume { hasCalendarPermission(context) }
    var permissionTick by remember { mutableIntStateOf(0) }
    val requestPermission = rememberPermission(Need.CALENDAR) { permissionTick++ }
    var calendars by remember { mutableStateOf<List<LocalCalendarInfo>>(emptyList()) }
    val visibleSet = remember(settings.visibleCalendarIds) { settings.visibleCalendarIds.toSet() }

    LaunchedEffect(permissionGranted, permissionTick) {
        calendars = if (permissionGranted) {
            withContext(Dispatchers.IO) { queryLocalCalendars(context) }
        } else {
            emptyList()
        }
    }

    fun save(change: Settings.() -> Settings) {
        ui.act.run { ui.data.updateSettings(change) }
    }

    CardScreen(stringResource(R.string.calendar_settings_title)) {
        NoticeCard(
            R.drawable.ic_shield_check,
            stringResource(R.string.calendar_filter_privacy_note),
            MaterialTheme.colorScheme.primary,
        )

        Section(R.string.calendar_permission_section) {
            Line(
                stringResource(
                    if (permissionGranted) {
                        R.string.calendar_permission_granted
                    } else {
                        R.string.calendar_permission_denied
                    },
                ),
                if (permissionGranted) null else stringResource(R.string.calendar_filter_permission_body),
                R.drawable.ic_calendar,
            )
            if (!permissionGranted) {
                Actions {
                    TextAction(R.string.calendar_filter_allow, onClick = requestPermission)
                    TextAction(R.string.common_open_settings) { context.openAppSettings() }
                }
            }
        }

        Section(R.string.calendar_summary_section) {
            SwitchLine(
                stringResource(R.string.calendar_summary_context_title),
                stringResource(R.string.calendar_summary_context_hint),
                settings.useCalendarContextForSummary,
            ) { on ->
                save { copy(useCalendarContextForSummary = on) }
            }
        }

        Section(R.string.calendar_visible_section) {
            if (!permissionGranted) {
                Hint(
                    stringResource(R.string.permission_calendar_denied),
                    Modifier.padding(Space.l),
                )
            } else if (calendars.isEmpty()) {
                Hint(
                    stringResource(R.string.calendar_filter_empty),
                    Modifier.padding(Space.l),
                )
            } else {
                Column(Modifier.fillMaxWidth().padding(horizontal = Space.l, vertical = Space.s)) {
                    CalendarCheckboxList(
                        calendars = calendars,
                        selectedIds = visibleSet,
                        onToggle = { id, checked ->
                            val next = toggleCalendarId(visibleSet, id, checked).toList().sorted()
                            save { copy(visibleCalendarIds = next) }
                        },
                        onToggleGroup = { nextSet ->
                            save { copy(visibleCalendarIds = nextSet.toList().sorted()) }
                        },
                    )
                }
                if (visibleSet.isNotEmpty()) {
                    Actions {
                        TextAction(R.string.calendar_filter_clear) {
                            save { copy(visibleCalendarIds = emptyList()) }
                        }
                    }
                }
            }
        }
    }
}
