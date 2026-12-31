package org.libreomi.app.ui

import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import org.libreomi.app.BuildConfig
import org.libreomi.app.R
import org.libreomi.app.device.DeviceLink
import org.libreomi.app.platform.isBatteryUnrestricted
import uniffi.weft.Settings

@Composable
fun SettingsScreen() {
    val ui = LocalUi.current
    val settings by ui.data.settings.collectAsStateWithLifecycle()
    val queueProgress = rememberQueueProgress().valueOrNull()
    val resources = LocalResources.current
    fun save(change: Settings.() -> Settings) {
        ui.act.run { ui.data.updateSettings(change) }
    }
    CardScreen(stringResource(R.string.tab_settings), canGoBack = false) {
        DeviceSection(settings)
        Section(R.string.settings_processing) {
            Hint(stringResource(R.string.settings_processing_desc), androidx.compose.ui.Modifier.padding(horizontal = Space.l, vertical = Space.xs))
            val stages = if (settings.stt == settings.llm) {
                stringResource(settings.stt.label())
            } else {
                stringResource(R.string.settings_processing_mixed, stringResource(settings.stt.label()), stringResource(settings.llm.label()))
            }
            Line(stringResource(R.string.processing_title), stages, R.drawable.ic_sliders_horizontal, onClick = { ui.go(Routes.PROCESSING) })
            Line(stringResource(R.string.models_title), stringResource(R.string.models_hint), R.drawable.ic_box, onClick = { ui.go(Routes.MODELS) })
            Line(
                stringResource(R.string.queue_title),
                queueProgress?.let { queueSummaryText(resources, it) } ?: stringResource(R.string.queue_empty),
                icon = R.drawable.ic_hourglass,
                onClick = { ui.go(Routes.QUEUE) },
            )
            Line(stringResource(R.string.audio_title), stringResource(R.string.audio_hint), R.drawable.ic_audio_lines, onClick = { ui.go(Routes.AUDIO_TEST) })
        }
        Section(R.string.settings_data) {
            Hint(stringResource(R.string.settings_data_desc), androidx.compose.ui.Modifier.padding(horizontal = Space.l, vertical = Space.xs))
            Line(
                stringResource(R.string.notes_title),
                stringResource(if (settings.vaultFolder.isEmpty()) R.string.notes_off else R.string.notes_on),
                icon = R.drawable.ic_file_text,
                onClick = { ui.go(Routes.NOTES) },
            )
            Line(
                stringResource(R.string.mcp_title),
                stringResource(if (settings.mcpEnabled) R.string.mcp_line_on else R.string.mcp_line_off),
                icon = R.drawable.ic_plug,
                onClick = { ui.go(Routes.MCP) },
            )
            BackupLines()
            Line(stringResource(R.string.stats_title), stringResource(R.string.stats_hint), R.drawable.ic_chart_column, onClick = { ui.go(Routes.STATS) })
        }
        NotificationSection(settings, ::save)
        Section(R.string.settings_general) {
            BatteryLine()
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
        }
        Section(R.string.settings_about) {
            Line(stringResource(R.string.privacy_title), stringResource(R.string.privacy_hint), R.drawable.ic_shield_check, onClick = { ui.go(Routes.PRIVACY) })
            Line(stringResource(R.string.about_title), BuildConfig.VERSION_NAME, R.drawable.ic_info, onClick = { ui.go(Routes.ABOUT) })
        }
        Section(R.string.settings_developer) {
            SwitchLine(
                stringResource(R.string.settings_capture),
                stringResource(R.string.settings_capture_hint),
                settings.captureBleSession,
            ) { save { copy(captureBleSession = it) } }
        }
    }
}

@Composable
private fun DeviceSection(settings: Settings) {
    val ui = LocalUi.current
    val controller = ui.services.device
    val device by controller.state.collectAsStateWithLifecycle()
    var forgetting by rememberSaveable { mutableStateOf(false) }
    val connect = rememberPermission(
        Need.BLUETOOTH,
        rememberBatteryPrompt { controller.connect(settings.savedDeviceId, settings.savedDeviceName) },
    )
    Section(R.string.settings_device) {
        val connected = device.link == DeviceLink.CONNECTED
        if (settings.savedDeviceId.isEmpty() && !connected) {
            Line(stringResource(R.string.device_none), stringResource(R.string.device_none_hint), R.drawable.ic_bluetooth, onClick = { ui.go(Routes.LIVE) })
            ButtonSettingsLine(settings)
            return@Section
        }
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
            onClick = if (connected) ({ ui.go(Routes.DEVICE) }) else null,
        )
        Actions {
            TextAction(R.string.device_forget, danger = true) { forgetting = true }
            if (device.link == DeviceLink.DISCONNECTED) TextAction(R.string.device_connect, onClick = connect)
        }
        ButtonSettingsLine(settings)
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
private fun NotificationSection(settings: Settings, save: (Settings.() -> Settings) -> Unit) {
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
    Section(R.string.settings_notifications) {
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
private fun BatteryLine() {
    val ui = LocalUi.current
    val context = LocalContext.current
    val exempt = rememberOnResume { isBatteryUnrestricted(context) }
    Line(
        stringResource(R.string.battery_title),
        stringResource(if (exempt) R.string.battery_exempt else R.string.battery_active),
        icon = R.drawable.ic_battery_full,
        onClick = { ui.go(Routes.BATTERY) },
    )
}
