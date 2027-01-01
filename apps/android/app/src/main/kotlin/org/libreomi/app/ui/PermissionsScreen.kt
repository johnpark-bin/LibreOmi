package org.libreomi.app.ui

import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.provider.Settings
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import org.libreomi.app.R
import org.libreomi.app.platform.isBatteryUnrestricted

enum class PermissionItemId {
    NOTIFICATIONS,
    BLUETOOTH,
    MICROPHONE,
    CALENDAR,
    BATTERY_OPTIMIZATION,
    EXACT_ALARM,
}

enum class PermissionRequirement {
    REQUIRED,
    RECOMMENDED,
    OPTIONAL,
}

enum class PermissionStatus {
    GRANTED,
    DENIED,
    NOT_REQUIRED,
}

enum class PermissionActionKind {
    NONE,
    REQUEST_DIALOG,
    OPEN_SYSTEM_SETTINGS,
}

data class PermissionRowState(
    val id: PermissionItemId,
    val requirement: PermissionRequirement,
    val status: PermissionStatus,
    val action: PermissionActionKind,
    val usesLegacyLocationBluetooth: Boolean = false,
)

internal data class PermissionSnapshot(
    val sdkInt: Int,
    val notificationsGranted: Boolean,
    val bluetoothGranted: Boolean,
    val microphoneGranted: Boolean,
    val calendarGranted: Boolean,
    val batteryUnrestricted: Boolean,
    val exactAlarmGranted: Boolean,
)

internal fun buildPermissionRows(snapshot: PermissionSnapshot): List<PermissionRowState> {
    val notificationsRequired = snapshot.sdkInt >= 33
    val exactAlarmRequired = snapshot.sdkInt >= 31
    val legacyBluetooth = snapshot.sdkInt <= 30
    return listOf(
        PermissionRowState(
            id = PermissionItemId.NOTIFICATIONS,
            requirement = PermissionRequirement.REQUIRED,
            status = when {
                !notificationsRequired -> PermissionStatus.NOT_REQUIRED
                snapshot.notificationsGranted -> PermissionStatus.GRANTED
                else -> PermissionStatus.DENIED
            },
            action = if (notificationsRequired && !snapshot.notificationsGranted) {
                PermissionActionKind.REQUEST_DIALOG
            } else {
                PermissionActionKind.NONE
            },
        ),
        PermissionRowState(
            id = PermissionItemId.BLUETOOTH,
            requirement = PermissionRequirement.REQUIRED,
            status = if (snapshot.bluetoothGranted) PermissionStatus.GRANTED else PermissionStatus.DENIED,
            action = if (!snapshot.bluetoothGranted) {
                PermissionActionKind.REQUEST_DIALOG
            } else {
                PermissionActionKind.NONE
            },
            usesLegacyLocationBluetooth = legacyBluetooth,
        ),
        PermissionRowState(
            id = PermissionItemId.MICROPHONE,
            requirement = PermissionRequirement.REQUIRED,
            status = if (snapshot.microphoneGranted) PermissionStatus.GRANTED else PermissionStatus.DENIED,
            action = if (!snapshot.microphoneGranted) {
                PermissionActionKind.REQUEST_DIALOG
            } else {
                PermissionActionKind.NONE
            },
        ),
        PermissionRowState(
            id = PermissionItemId.CALENDAR,
            requirement = PermissionRequirement.OPTIONAL,
            status = if (snapshot.calendarGranted) PermissionStatus.GRANTED else PermissionStatus.DENIED,
            action = if (!snapshot.calendarGranted) {
                PermissionActionKind.REQUEST_DIALOG
            } else {
                PermissionActionKind.NONE
            },
        ),
        PermissionRowState(
            id = PermissionItemId.BATTERY_OPTIMIZATION,
            requirement = PermissionRequirement.RECOMMENDED,
            status = if (snapshot.batteryUnrestricted) PermissionStatus.GRANTED else PermissionStatus.DENIED,
            action = if (!snapshot.batteryUnrestricted) {
                PermissionActionKind.OPEN_SYSTEM_SETTINGS
            } else {
                PermissionActionKind.NONE
            },
        ),
        PermissionRowState(
            id = PermissionItemId.EXACT_ALARM,
            requirement = PermissionRequirement.OPTIONAL,
            status = when {
                !exactAlarmRequired -> PermissionStatus.NOT_REQUIRED
                snapshot.exactAlarmGranted -> PermissionStatus.GRANTED
                else -> PermissionStatus.DENIED
            },
            action = if (exactAlarmRequired && !snapshot.exactAlarmGranted) {
                PermissionActionKind.OPEN_SYSTEM_SETTINGS
            } else {
                PermissionActionKind.NONE
            },
        ),
    )
}

/** `NOT_REQUIRED` 항목을 제외한 `(허용 건수, 전체 대상 건수)`를 계산한다. */
internal fun summarizePermissionRows(rows: List<PermissionRowState>): Pair<Int, Int> {
    val active = rows.filter { it.status != PermissionStatus.NOT_REQUIRED }
    return active.count { it.status == PermissionStatus.GRANTED } to active.size
}

/**
 * 폴더블 기기 여부를 안전하게 판별한다.
 * 힌지 `FoldingFeature`나 힌지 각도 센서가 있으면 폴더블로 보고,
 * 센서를 노출하지 않는 삼성 폴더블 모델(`SM-F*`, `SM-W*`, `FOLD`)과 정사각형 펼친 화면도 함께 허용한다.
 */
internal fun isFoldableDevice(
    hasHingeFeature: Boolean,
    hasHingeSensorFeature: Boolean,
    manufacturer: String?,
    model: String?,
    widthDp: Float,
    heightDp: Float,
): Boolean {
    if (hasHingeFeature || hasHingeSensorFeature) return true
    val mfg = manufacturer.orEmpty().trim().lowercase()
    val mdl = model.orEmpty().trim().uppercase()
    if ("samsung" in mfg) {
        if (mdl.startsWith("SM-F") || mdl.startsWith("SM-W") || "FOLD" in mdl) return true
        val minDim = minOf(widthDp, heightDp)
        val maxDim = maxOf(widthDp, heightDp)
        if (minDim >= 500f && maxDim in 500f..999.9f && (minDim / maxDim) >= 0.72f) return true
    }
    return false
}

internal fun readPermissionSnapshot(context: Context): PermissionSnapshot = PermissionSnapshot(
    sdkInt = Build.VERSION.SDK_INT,
    notificationsGranted = Need.NOTIFICATIONS.granted(context),
    bluetoothGranted = Need.BLUETOOTH.granted(context),
    microphoneGranted = Need.MICROPHONE.granted(context),
    calendarGranted = Need.CALENDAR.granted(context),
    batteryUnrestricted = isBatteryUnrestricted(context),
    exactAlarmGranted = context.canUseExactAlarms(),
)

/** 설정 목록에 보일 권한 허용 요약 문구. */
@Composable
fun permissionsSummaryText(context: Context): String {
    val rows = rememberOnResume { buildPermissionRows(readPermissionSnapshot(context)) }
    val (granted, total) = summarizePermissionRows(rows)
    return stringResource(R.string.permissions_summary, granted, total)
}

/** 앱 전체 권한 상태 확인 및 직접 요청/시스템 설정 이동 화면(`docs/11-ui-guide.md` §8). */
@Composable
fun PermissionsScreen() {
    val ui = LocalUi.current
    val context = LocalContext.current
    val adaptive = LocalWindowAdaptiveInfo.current
    var refreshTick by remember { mutableIntStateOf(0) }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { refreshTick++ }

    val rows = remember(context, refreshTick) { buildPermissionRows(readPermissionSnapshot(context)) }
    val (grantedCount, totalCount) = remember(rows) { summarizePermissionRows(rows) }
    val runtimeRows = remember(rows) { rows.filter { it.id.isRuntimePermission() } }
    val systemRows = remember(rows) { rows.filterNot { it.id.isRuntimePermission() } }

    val askNotifications = rememberPermission(Need.NOTIFICATIONS) { refreshTick++ }
    val askBluetooth = rememberPermission(Need.BLUETOOTH) { refreshTick++ }
    val askMicrophone = rememberPermission(Need.MICROPHONE) { refreshTick++ }
    val askCalendar = rememberPermission(Need.CALENDAR) { refreshTick++ }
    val requestBattery = rememberBatteryRequest { refreshTick++ }

    val hasHingeSensorFeature = remember(context) {
        context.packageManager.hasSystemFeature(PackageManager.FEATURE_SENSOR_HINGE_ANGLE)
    }
    val showFoldGuide = isFoldableDevice(
        hasHingeFeature = adaptive.hinge != null,
        hasHingeSensorFeature = hasHingeSensorFeature,
        manufacturer = Build.MANUFACTURER,
        model = Build.MODEL,
        widthDp = adaptive.widthDp,
        heightDp = adaptive.heightDp,
    )

    fun onRequest(id: PermissionItemId) {
        when (id) {
            PermissionItemId.NOTIFICATIONS -> askNotifications()
            PermissionItemId.BLUETOOTH -> askBluetooth()
            PermissionItemId.MICROPHONE -> askMicrophone()
            PermissionItemId.CALENDAR -> askCalendar()
            PermissionItemId.BATTERY_OPTIMIZATION -> requestBattery()
            PermissionItemId.EXACT_ALARM -> context.openSystem(ui.act, context.exactAlarmSettings())
        }
    }

    fun onOpenSystemSettings(id: PermissionItemId) {
        when (id) {
            PermissionItemId.BATTERY_OPTIMIZATION -> requestBattery()
            PermissionItemId.EXACT_ALARM -> context.openSystem(ui.act, context.exactAlarmSettings())
            PermissionItemId.NOTIFICATIONS,
            PermissionItemId.BLUETOOTH,
            PermissionItemId.MICROPHONE,
            PermissionItemId.CALENDAR,
            -> context.openAppSettings()
        }
    }

    CardScreen(stringResource(R.string.permissions_title)) {
        NoticeCard(
            icon = if (grantedCount == totalCount) R.drawable.ic_circle_check else R.drawable.ic_shield_check,
            text = stringResource(R.string.permissions_summary, grantedCount, totalCount),
            tint = if (grantedCount == totalCount) MaterialTheme.colorScheme.ok else MaterialTheme.colorScheme.primary,
            detail = stringResource(R.string.permissions_summary_hint),
        )

        Section(R.string.permissions_section_app) {
            for (row in runtimeRows) {
                PermissionRow(
                    row = row,
                    onRequest = { onRequest(row.id) },
                    onOpenSettings = { onOpenSystemSettings(row.id) },
                )
            }
        }

        Section(R.string.permissions_section_system) {
            for (row in systemRows) {
                PermissionRow(
                    row = row,
                    onRequest = { onRequest(row.id) },
                    onOpenSettings = { onOpenSystemSettings(row.id) },
                )
            }
        }

        if (showFoldGuide) {
            Section(R.string.permissions_fold_section) {
                NoticeCard(
                    icon = R.drawable.ic_smartphone,
                    text = stringResource(R.string.permissions_fold_title),
                    tint = MaterialTheme.colorScheme.primary,
                    detail = stringResource(R.string.permissions_fold_body),
                ) {
                    TextAction(R.string.permissions_open_display_settings) {
                        context.openSystem(ui.act, Intent(Settings.ACTION_DISPLAY_SETTINGS))
                    }
                }
            }
        }
    }
}

private fun PermissionItemId.isRuntimePermission(): Boolean = when (this) {
    PermissionItemId.NOTIFICATIONS,
    PermissionItemId.BLUETOOTH,
    PermissionItemId.MICROPHONE,
    PermissionItemId.CALENDAR,
    -> true
    PermissionItemId.BATTERY_OPTIMIZATION,
    PermissionItemId.EXACT_ALARM,
    -> false
}

@Composable
private fun PermissionRow(
    row: PermissionRowState,
    onRequest: () -> Unit,
    onOpenSettings: () -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    Column(
        Modifier.fillMaxWidth().padding(horizontal = Space.l, vertical = Space.m),
        verticalArrangement = Arrangement.spacedBy(Space.s),
    ) {
        Row(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(Space.m),
            verticalAlignment = Alignment.Top,
        ) {
            AppIcon(row.id.icon(), null, tint = scheme.primary)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(Space.xs)) {
                Text(stringResource(row.id.title()), style = MaterialTheme.typography.titleMedium)
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(Space.s),
                    verticalArrangement = Arrangement.spacedBy(Space.xs),
                ) {
                    RequirementBadge(row.requirement)
                    StatusBadge(row.status)
                }
                Hint(stringResource(row.purposeRes()))
            }
        }
        if (row.action != PermissionActionKind.NONE) {
            FlowRow(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(Space.xs, Alignment.End),
                verticalArrangement = Arrangement.spacedBy(Space.hair),
                itemVerticalAlignment = Alignment.CenterVertically,
            ) {
                when (row.action) {
                    PermissionActionKind.REQUEST_DIALOG -> {
                        TextAction(R.string.permissions_request, onClick = onRequest)
                        TextAction(R.string.permissions_open_system_settings, onClick = onOpenSettings)
                    }
                    PermissionActionKind.OPEN_SYSTEM_SETTINGS -> {
                        TextAction(R.string.permissions_open_system_settings, onClick = onOpenSettings)
                    }
                    PermissionActionKind.NONE -> Unit
                }
            }
        }
    }
}

@Composable
private fun RequirementBadge(requirement: PermissionRequirement) {
    val scheme = MaterialTheme.colorScheme
    val (labelRes, container, content) = when (requirement) {
        PermissionRequirement.REQUIRED -> Triple(
            R.string.permissions_req_required,
            scheme.primaryContainer,
            scheme.onPrimaryContainer,
        )
        PermissionRequirement.RECOMMENDED -> Triple(
            R.string.permissions_req_recommended,
            scheme.warnContainer,
            scheme.onWarnContainer,
        )
        PermissionRequirement.OPTIONAL -> Triple(
            R.string.permissions_req_optional,
            scheme.surfaceContainerHigh,
            scheme.onSurfaceVariant,
        )
    }
    Text(
        stringResource(labelRes),
        Modifier
            .clip(MaterialTheme.shapes.small)
            .background(container)
            .padding(horizontal = Space.s, vertical = Space.hair),
        color = content,
        style = MaterialTheme.typography.bodyMedium,
    )
}

@Composable
private fun StatusBadge(status: PermissionStatus) {
    val scheme = MaterialTheme.colorScheme
    val icon: Int
    val labelRes: Int
    val tint: Color
    when (status) {
        PermissionStatus.GRANTED -> {
            icon = R.drawable.ic_circle_check
            labelRes = R.string.permissions_status_granted
            tint = scheme.ok
        }
        PermissionStatus.DENIED -> {
            icon = R.drawable.ic_triangle_exclamation_point
            labelRes = R.string.permissions_status_denied
            tint = scheme.warn
        }
        PermissionStatus.NOT_REQUIRED -> {
            icon = R.drawable.ic_info
            labelRes = R.string.permissions_status_not_required
            tint = scheme.onSurfaceVariant
        }
    }
    Row(
        horizontalArrangement = Arrangement.spacedBy(Space.xs),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        AppIcon(icon, null, Modifier.size(Sizes.iconSmall), tint = tint)
        Text(stringResource(labelRes), color = tint, style = MaterialTheme.typography.bodyMedium)
    }
}

@DrawableRes
private fun PermissionItemId.icon(): Int = when (this) {
    PermissionItemId.NOTIFICATIONS -> R.drawable.ic_bell
    PermissionItemId.BLUETOOTH -> R.drawable.ic_bluetooth
    PermissionItemId.MICROPHONE -> R.drawable.ic_mic
    PermissionItemId.CALENDAR -> R.drawable.ic_calendar
    PermissionItemId.BATTERY_OPTIMIZATION -> R.drawable.ic_battery_full
    PermissionItemId.EXACT_ALARM -> R.drawable.ic_rotate_ccw_clock
}

@StringRes
private fun PermissionItemId.title(): Int = when (this) {
    PermissionItemId.NOTIFICATIONS -> R.string.settings_notifications
    PermissionItemId.BLUETOOTH -> R.string.privacy_bluetooth
    PermissionItemId.MICROPHONE -> R.string.source_phone
    PermissionItemId.CALENDAR -> R.string.privacy_calendar
    PermissionItemId.BATTERY_OPTIMIZATION -> R.string.battery_title
    PermissionItemId.EXACT_ALARM -> R.string.settings_exact
}

@StringRes
private fun PermissionRowState.purposeRes(): Int = when (id) {
    PermissionItemId.NOTIFICATIONS -> R.string.permissions_notifications_purpose
    PermissionItemId.BLUETOOTH -> if (usesLegacyLocationBluetooth) {
        R.string.permissions_bluetooth_legacy_purpose
    } else {
        R.string.permissions_bluetooth_purpose
    }
    PermissionItemId.MICROPHONE -> R.string.permissions_microphone_purpose
    PermissionItemId.CALENDAR -> R.string.permissions_calendar_purpose
    PermissionItemId.BATTERY_OPTIMIZATION -> R.string.permissions_battery_purpose
    PermissionItemId.EXACT_ALARM -> R.string.permissions_exact_alarm_purpose
}
