package org.libreomi.app.ui

import androidx.annotation.StringRes
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import org.libreomi.app.BuildConfig
import org.libreomi.app.R
import org.libreomi.app.device.DeviceLink
import org.libreomi.app.platform.hasCalendarPermission
import org.libreomi.app.platform.isBatteryUnrestricted
import org.libreomi.app.widget.WIDGET_SOURCE_OMI
import org.libreomi.app.widget.WIDGET_SOURCE_PHONE_MIC
import org.libreomi.app.widget.parseWidgetInputSource
import org.libreomi.app.widget.widgetInputSourceValue
import uniffi.weft.CoreException
import uniffi.weft.Settings

/** 교차 플랫폼 설정 4그룹(`docs/11-ui-guide.md` §8). */
enum class SettingsGroup(@param:StringRes val titleRes: Int, @param:StringRes val descriptionRes: Int) {
    PROCESSING_AI(R.string.settings_group_processing_ai, R.string.settings_group_processing_ai_desc),
    AUDIO_DEVICE(R.string.settings_group_audio_device, R.string.settings_group_audio_device_desc),
    EDITING_AUTOMATION(R.string.settings_group_editing_automation, R.string.settings_group_editing_automation_desc),
    DATA_APP(R.string.settings_group_data_app, R.string.settings_group_data_app_desc),
}

/** 설정 화면에 반드시 유지할 항목 키(누락·중복 검증용). */
enum class SettingsEntryKey {
    PROCESSING,
    MODELS,
    CLOUD_MODELS,
    SERVERS,
    QUEUE,
    SPEAKERS,
    OMI_DEVICE,
    OMI_BUTTON,
    AUDIO_TEST,
    BATTERY,
    WIDGET_SOURCE,
    CALENDAR_SETTINGS,
    NOTES,
    REPLACEMENTS,
    MCP,
    NOTIFICATIONS,
    BACKUP,
    STATS,
    LANGUAGE,
    PERMISSIONS,
    PRIVACY,
    ABOUT,
    DEVELOPER_BLE_CAPTURE,
}

/** 4개 주 그룹별 항목 매핑. */
val SETTINGS_GROUP_ENTRIES: Map<SettingsGroup, List<SettingsEntryKey>> = linkedMapOf(
    SettingsGroup.PROCESSING_AI to listOf(
        SettingsEntryKey.PROCESSING,
        SettingsEntryKey.MODELS,
        SettingsEntryKey.CLOUD_MODELS,
        SettingsEntryKey.SERVERS,
        SettingsEntryKey.QUEUE,
        SettingsEntryKey.SPEAKERS,
    ),
    SettingsGroup.AUDIO_DEVICE to listOf(
        SettingsEntryKey.OMI_DEVICE,
        SettingsEntryKey.OMI_BUTTON,
        SettingsEntryKey.AUDIO_TEST,
        SettingsEntryKey.BATTERY,
        SettingsEntryKey.WIDGET_SOURCE,
        SettingsEntryKey.CALENDAR_SETTINGS,
    ),
    SettingsGroup.EDITING_AUTOMATION to listOf(
        SettingsEntryKey.NOTES,
        SettingsEntryKey.REPLACEMENTS,
        SettingsEntryKey.MCP,
        SettingsEntryKey.NOTIFICATIONS,
    ),
    SettingsGroup.DATA_APP to listOf(
        SettingsEntryKey.BACKUP,
        SettingsEntryKey.STATS,
        SettingsEntryKey.LANGUAGE,
        SettingsEntryKey.PERMISSIONS,
        SettingsEntryKey.PRIVACY,
        SettingsEntryKey.ABOUT,
    ),
)

/** 하단에 접어 두는 개발자 섹션 항목. */
val DEVELOPER_SETTINGS_ENTRIES: List<SettingsEntryKey> = listOf(
    SettingsEntryKey.DEVELOPER_BLE_CAPTURE,
)

/** 설정 2패인의 우측 상세 영역에 표시할 수 있는 하위 경로. */
internal val SETTINGS_DETAIL_ROUTES: Set<String> = setOf(
    Routes.PROCESSING,
    Routes.MODELS,
    Routes.CLOUD_MODELS,
    Routes.SERVERS,
    Routes.QUEUE,
    Routes.SPEAKERS,
    Routes.DEVICE,
    Routes.BUTTON_SETTINGS,
    Routes.SD_CARD,
    Routes.AUDIO_TEST,
    Routes.BATTERY,
    Routes.CALENDAR_SETTINGS,
    Routes.NOTES,
    Routes.REPLACEMENTS,
    Routes.MCP,
    Routes.STATS,
    Routes.PERMISSIONS,
    Routes.PRIVACY,
    Routes.ABOUT,
)

internal fun isSettingsDetailRoute(route: String): Boolean =
    route in SETTINGS_DETAIL_ROUTES || route.startsWith("${Routes.MODELS}/")

internal fun isSettingsDetailRoutePattern(pattern: String): Boolean =
    pattern in SETTINGS_DETAIL_ROUTES || pattern == Routes.MODELS_FILTERED

internal fun resolveSettingsRoute(pattern: String, filterArg: String?): String =
    if (pattern == Routes.MODELS_FILTERED) Routes.models(ModelFilter.fromRouteArg(filterArg)) else pattern

internal fun settingsBaseRoute(route: String): String = when {
    route.startsWith("${Routes.MODELS}/") -> Routes.MODELS
    route == Routes.SD_CARD -> Routes.DEVICE
    else -> route
}

@Composable
fun SettingsScreen(
    selectedDetailRoute: String? = null,
    onSelectDetailRoute: (String) -> Unit = {},
) {
    val rootUi = LocalUi.current
    val adaptive = LocalWindowAdaptiveInfo.current
    val twoPane = adaptive.useTwoPane
    val activeDetailRoute = selectedDetailRoute?.takeIf(::isSettingsDetailRoute) ?: Routes.PROCESSING
    val openDetail: (String) -> Unit = { target ->
        if (twoPane && isSettingsDetailRoute(target)) {
            onSelectDetailRoute(target)
        } else {
            rootUi.go(target)
        }
    }
    if (!twoPane) {
        SettingsListPane(selectedBaseRoute = null, openDetail = openDetail)
        return
    }
    val selectedBase = settingsBaseRoute(activeDetailRoute)
    var speakersRefreshTick by remember { mutableIntStateOf(0) }
    val detailUi = remember(rootUi, onSelectDetailRoute) {
        Ui(
            services = rootUi.services,
            act = rootUi.act,
            snackbar = rootUi.snackbar,
            go = { target ->
                if (isSettingsDetailRoute(target)) {
                    onSelectDetailRoute(target)
                } else {
                    rootUi.go(target)
                }
            },
            back = { onSelectDetailRoute(Routes.PROCESSING) },
        )
    }
    AdaptiveTwoPane(
        info = adaptive,
        listPane = {
            SettingsListPane(
                selectedBaseRoute = selectedBase,
                speakersRefreshTick = speakersRefreshTick,
                openDetail = openDetail,
            )
        },
        detailPane = {
            CompositionLocalProvider(LocalUi provides detailUi) {
                SettingsDetailPane(activeDetailRoute) { speakersRefreshTick++ }
            }
        },
    )
}

@Composable
private fun SettingsDetailPane(route: String, onSpeakersChanged: () -> Unit) = key(route) {
    when {
        route == Routes.PROCESSING -> ProcessingScreen()
        route == Routes.MODELS -> ModelsScreen()
        route.startsWith("${Routes.MODELS}/") -> {
            ModelsScreen(initialFilter = ModelFilter.fromRouteArg(route.removePrefix("${Routes.MODELS}/")))
        }
        route == Routes.CLOUD_MODELS -> CloudModelsScreen()
        route == Routes.SERVERS -> ServersScreen()
        route == Routes.QUEUE -> QueueScreen()
        route == Routes.SPEAKERS -> SpeakersScreen(onChanged = onSpeakersChanged)
        route == Routes.DEVICE -> DeviceScreen()
        route == Routes.BUTTON_SETTINGS -> ButtonSettingsScreen()
        route == Routes.SD_CARD -> SdCardScreen()
        route == Routes.AUDIO_TEST -> AudioTestScreen()
        route == Routes.BATTERY -> BatteryScreen()
        route == Routes.CALENDAR_SETTINGS -> CalendarSettingsScreen()
        route == Routes.NOTES -> NotesScreen()
        route == Routes.REPLACEMENTS -> ReplacementsScreen()
        route == Routes.MCP -> McpScreen()
        route == Routes.STATS -> StatsScreen()
        route == Routes.PERMISSIONS -> PermissionsScreen()
        route == Routes.PRIVACY -> PrivacyScreen()
        route == Routes.ABOUT -> AboutScreen()
        else -> ProcessingScreen()
    }
}

@Composable
private fun SettingsListPane(
    selectedBaseRoute: String?,
    speakersRefreshTick: Int = 0,
    openDetail: (String) -> Unit,
) {
    val ui = LocalUi.current
    val settings by ui.data.settings.collectAsStateWithLifecycle()
    val queueProgress = rememberQueueProgress().valueOrNull()
    val resources = LocalResources.current
    var developerExpanded by rememberSaveable { mutableStateOf(false) }
    var speakerCount by remember { mutableStateOf<Int?>(null) }
    var resumeTick by remember { mutableIntStateOf(0) }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { resumeTick++ }
    LaunchedEffect(selectedBaseRoute, speakersRefreshTick, resumeTick) {
        speakerCount = try {
            ui.data.io { speakerProfiles().size }
        } catch (_: CoreException) {
            null
        }
    }
    fun save(change: Settings.() -> Settings) {
        ui.act.run { ui.data.updateSettings(change) }
    }
    CardScreen(stringResource(R.string.tab_settings), canGoBack = false) {
        // 1. 처리 · AI
        Section(SettingsGroup.PROCESSING_AI.titleRes, SettingsGroup.PROCESSING_AI.descriptionRes) {
            val stages = if (settings.stt == settings.llm) {
                stringResource(settings.stt.label())
            } else {
                stringResource(R.string.settings_processing_mixed, stringResource(settings.stt.label()), stringResource(settings.llm.label()))
            }
            Line(
                stringResource(R.string.processing_title),
                stages,
                R.drawable.ic_sliders_horizontal,
                selected = selectedBaseRoute == Routes.PROCESSING,
                onClick = { openDetail(Routes.PROCESSING) },
            )
            Line(
                stringResource(R.string.models_title),
                stringResource(R.string.models_hint),
                R.drawable.ic_box,
                selected = selectedBaseRoute == Routes.MODELS,
                onClick = { openDetail(Routes.MODELS) },
            )
            Line(
                stringResource(R.string.cloud_models_title),
                cloudModelsSummaryText(settings),
                R.drawable.ic_cloud,
                selected = selectedBaseRoute == Routes.CLOUD_MODELS,
                onClick = { openDetail(Routes.CLOUD_MODELS) },
            )
            Line(
                stringResource(R.string.servers_title),
                serversSummaryText(settings),
                R.drawable.ic_server,
                selected = selectedBaseRoute == Routes.SERVERS,
                onClick = { openDetail(Routes.SERVERS) },
            )
            Line(
                stringResource(R.string.queue_title),
                queueProgress?.let { queueSummaryText(resources, it) } ?: stringResource(R.string.queue_empty),
                icon = R.drawable.ic_hourglass,
                selected = selectedBaseRoute == Routes.QUEUE,
                onClick = { openDetail(Routes.QUEUE) },
            )
            Line(
                stringResource(R.string.speakers_directory_title),
                when (val count = speakerCount) {
                    null, 0 -> stringResource(R.string.speakers_directory_summary_empty)
                    else -> stringResource(R.string.speakers_directory_summary_count, count)
                },
                icon = R.drawable.ic_users,
                selected = selectedBaseRoute == Routes.SPEAKERS,
                onClick = { openDetail(Routes.SPEAKERS) },
            )
        }

        // 2. 오디오 · 기기
        DeviceAudioSection(settings, selectedBaseRoute, openDetail, ::save)

        // 3. 편집 · 자동화
        EditingAutomationSection(settings, selectedBaseRoute, openDetail, ::save)

        // 4. 데이터 · 앱
        Section(SettingsGroup.DATA_APP.titleRes, SettingsGroup.DATA_APP.descriptionRes) {
            BackupLines()
            Line(
                stringResource(R.string.stats_title),
                stringResource(R.string.stats_hint),
                R.drawable.ic_chart_column,
                selected = selectedBaseRoute == Routes.STATS,
                onClick = { openDetail(Routes.STATS) },
            )
            ChoiceLine(
                stringResource(R.string.settings_language),
                settings.appLanguage,
                listOf(
                    "" to stringResource(R.string.settings_language_system),
                    "en" to stringResource(R.string.language_english),
                    "ko" to stringResource(R.string.language_korean),
                ),
                R.drawable.ic_languages,
            ) { save { copy(appLanguage = it) } }
            val context = LocalContext.current
            Line(
                stringResource(R.string.permissions_title),
                permissionsSummaryText(context),
                R.drawable.ic_list_checks,
                selected = selectedBaseRoute == Routes.PERMISSIONS,
                onClick = { openDetail(Routes.PERMISSIONS) },
            )
            Line(
                stringResource(R.string.privacy_title),
                stringResource(R.string.privacy_hint),
                R.drawable.ic_shield_check,
                selected = selectedBaseRoute == Routes.PRIVACY,
                onClick = { openDetail(Routes.PRIVACY) },
            )
            Line(
                stringResource(R.string.about_title),
                BuildConfig.VERSION_NAME,
                R.drawable.ic_info,
                selected = selectedBaseRoute == Routes.ABOUT,
                onClick = { openDetail(Routes.ABOUT) },
            )
        }

        // 개발자(하단 분리 · 기본 접힘)
        Section(R.string.settings_developer) {
            val summary = stringResource(
                if (settings.captureBleSession) {
                    R.string.settings_developer_summary_on
                } else {
                    R.string.settings_developer_summary_off
                },
            )
            Row(
                Modifier
                    .fillMaxWidth()
                    .clickable(role = Role.Button) { developerExpanded = !developerExpanded }
                    .padding(horizontal = Space.l, vertical = Space.m),
                horizontalArrangement = Arrangement.spacedBy(Space.m),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(Modifier.weight(1f)) {
                    Text(stringResource(R.string.settings_developer_hint), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    Hint(summary)
                }
                AppIcon(
                    R.drawable.ic_chevron_right,
                    null,
                    Modifier.rotate(if (developerExpanded) 90f else 0f),
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            if (developerExpanded) {
                SwitchLine(
                    stringResource(R.string.settings_capture),
                    stringResource(R.string.settings_capture_hint),
                    settings.captureBleSession,
                ) { save { copy(captureBleSession = it) } }
            }
        }
    }
}

@Composable
private fun DeviceAudioSection(
    settings: Settings,
    selectedBaseRoute: String?,
    openDetail: (String) -> Unit,
    save: (Settings.() -> Settings) -> Unit,
) {
    val ui = LocalUi.current
    val controller = ui.services.device
    val device by controller.state.collectAsStateWithLifecycle()
    var forgetting by rememberSaveable { mutableStateOf(false) }
    val connect = rememberPermission(
        Need.BLUETOOTH,
        rememberBatteryPrompt { controller.connect(settings.savedDeviceId, settings.savedDeviceName) },
    )
    Section(SettingsGroup.AUDIO_DEVICE.titleRes, SettingsGroup.AUDIO_DEVICE.descriptionRes) {
        val connected = device.link == DeviceLink.CONNECTED
        if (settings.savedDeviceId.isEmpty() && !connected) {
            Line(stringResource(R.string.device_none), stringResource(R.string.device_none_hint), R.drawable.ic_bluetooth, onClick = { ui.go(Routes.LIVE) })
        } else {
            val name = device.name.ifBlank { settings.savedDeviceName }.ifBlank { stringResource(R.string.device_omi) }
            Line(
                name,
                stringResource(
                    when (device.link) {
                        DeviceLink.CONNECTED -> R.string.device_connected
                        DeviceLink.CONNECTING -> R.string.device_connecting
                        DeviceLink.RECONNECTING -> R.string.device_reconnecting
                        DeviceLink.DISCONNECTED -> R.string.device_saved
                    },
                ),
                icon = R.drawable.ic_bluetooth,
                selected = connected && selectedBaseRoute == Routes.DEVICE,
                onClick = if (connected) ({ openDetail(Routes.DEVICE) }) else null,
            )
            Actions {
                TextAction(R.string.device_forget, danger = true) { forgetting = true }
                if (device.link == DeviceLink.DISCONNECTED) TextAction(R.string.device_connect, onClick = connect)
            }
        }
        ButtonSettingsLine(settings, selected = selectedBaseRoute == Routes.BUTTON_SETTINGS)
        Line(
            stringResource(R.string.audio_title),
            stringResource(R.string.audio_hint),
            R.drawable.ic_audio_lines,
            selected = selectedBaseRoute == Routes.AUDIO_TEST,
            onClick = { openDetail(Routes.AUDIO_TEST) },
        )
        BatteryLine(selected = selectedBaseRoute == Routes.BATTERY, openDetail = openDetail)
        val widgetSourceValue = widgetInputSourceValue(parseWidgetInputSource(settings.widgetInputSource))
        ChoiceLine(
            stringResource(R.string.settings_widget_source),
            widgetSourceValue,
            listOf(
                WIDGET_SOURCE_OMI to stringResource(R.string.source_omi),
                WIDGET_SOURCE_PHONE_MIC to stringResource(R.string.source_phone),
            ),
            R.drawable.ic_mic,
        ) { next -> save { copy(widgetInputSource = next) } }
        val context = LocalContext.current
        val calendarGranted = rememberOnResume { hasCalendarPermission(context) }
        Line(
            stringResource(R.string.calendar_settings_title),
            calendarSettingsSummaryText(settings, calendarGranted),
            icon = R.drawable.ic_calendar,
            selected = selectedBaseRoute == Routes.CALENDAR_SETTINGS,
            onClick = { openDetail(Routes.CALENDAR_SETTINGS) },
        )
    }
    if (forgetting) {
        ConfirmDialog(
            stringResource(R.string.device_forget_title),
            stringResource(R.string.device_forget_body),
            R.string.device_forget,
            onDismiss = { forgetting = false },
        ) { controller.forget() }
    }
}

@Composable
private fun EditingAutomationSection(
    settings: Settings,
    selectedBaseRoute: String?,
    openDetail: (String) -> Unit,
    save: (Settings.() -> Settings) -> Unit,
) {
    val ui = LocalUi.current
    val context = LocalContext.current
    val allowed = rememberOnResume { Need.NOTIFICATIONS.granted(context) }
    val exactAllowed = rememberOnResume { context.canUseExactAlarms() }
    // 시스템 화면에 다녀온 뒤 허용됐을 때만 켠다.
    var wantsExact by rememberSaveable { mutableStateOf(false) }
    var explaining by rememberSaveable { mutableStateOf(false) }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) {
        if (wantsExact) {
            wantsExact = false
            if (context.canUseExactAlarms()) save { copy(exactTaskReminders = true) } else ui.act.show(R.string.settings_exact_denied)
        }
    }
    Section(SettingsGroup.EDITING_AUTOMATION.titleRes, SettingsGroup.EDITING_AUTOMATION.descriptionRes) {
        Line(
            stringResource(R.string.notes_title),
            stringResource(if (settings.vaultFolder.isEmpty()) R.string.notes_off else R.string.notes_on),
            icon = R.drawable.ic_file_text,
            selected = selectedBaseRoute == Routes.NOTES,
            onClick = { openDetail(Routes.NOTES) },
        )
        val count = settings.replacements.size
        Line(
            stringResource(R.string.replacements_title),
            if (count == 0) {
                stringResource(R.string.replacements_count_empty)
            } else {
                stringResource(R.string.replacements_count, count)
            },
            icon = R.drawable.ic_pencil,
            selected = selectedBaseRoute == Routes.REPLACEMENTS,
            onClick = { openDetail(Routes.REPLACEMENTS) },
        )
        Line(
            stringResource(R.string.mcp_title),
            stringResource(if (settings.mcpEnabled) R.string.mcp_line_on else R.string.mcp_line_off),
            icon = R.drawable.ic_plug,
            selected = selectedBaseRoute == Routes.MCP,
            onClick = { openDetail(Routes.MCP) },
        )
        if (!allowed) {
            Line(
                stringResource(R.string.settings_notifications_blocked),
                stringResource(R.string.permission_notifications_denied),
                onClick = rememberPermission(Need.NOTIFICATIONS) {},
            )
        }
        SwitchLine(stringResource(R.string.settings_battery), stringResource(R.string.settings_battery_hint), settings.notifyBattery) {
            save { copy(notifyBattery = it) }
        }
        SwitchLine(
            stringResource(R.string.settings_reminders), stringResource(R.string.settings_reminders_hint), settings.notifyTaskReminders,
        ) { save { copy(notifyTaskReminders = it) } }
        SwitchLine(
            stringResource(R.string.settings_exact),
            stringResource(if (exactAllowed) R.string.settings_exact_hint else R.string.settings_exact_needs),
            settings.exactTaskReminders && exactAllowed,
        ) { on ->
            if (on && !exactAllowed) explaining = true else save { copy(exactTaskReminders = on) }
        }
        SwitchLine(
            stringResource(R.string.settings_thinking), stringResource(R.string.settings_thinking_hint), settings.notifyProcessing,
        ) { save { copy(notifyProcessing = it) } }
    }
    if (explaining) {
        ConfirmDialog(
            stringResource(R.string.settings_exact),
            stringResource(R.string.settings_exact_body),
            R.string.common_open_settings,
            danger = false,
            onDismiss = { explaining = false },
        ) {
            wantsExact = true
            context.openSystem(ui.act, context.exactAlarmSettings())
        }
    }
}

@Composable
private fun BatteryLine(selected: Boolean, openDetail: (String) -> Unit) {
    val ui = LocalUi.current
    val context = LocalContext.current
    val exempt = rememberOnResume { isBatteryUnrestricted(context) }
    Line(
        stringResource(R.string.battery_title),
        stringResource(if (exempt) R.string.battery_exempt else R.string.battery_active),
        icon = R.drawable.ic_battery_full,
        selected = selected,
        onClick = { openDetail(Routes.BATTERY) },
    )
}
