package org.libreomi.app.ui

import android.Manifest
import android.annotation.SuppressLint
import android.app.AlarmManager
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.activity.compose.LocalActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts.RequestMultiplePermissions
import androidx.activity.result.contract.ActivityResultContracts.StartActivityForResult
import androidx.annotation.StringRes
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import org.libreomi.app.R
import org.libreomi.app.platform.isBatteryUnrestricted
import uniffi.weft.Source

/** 기능이 처음 필요할 때 요청하는 권한 묶음. */
enum class Need(@param:StringRes val denied: Int) {
    BLUETOOTH(R.string.permission_bluetooth_denied),
    MICROPHONE(R.string.permission_microphone_denied),
    NOTIFICATIONS(R.string.permission_notifications_denied),
    CALENDAR(R.string.permission_calendar_denied),
    ;

    /** 이 Android 버전에서 물어야 하는 것. 비어 있으면 물을 필요가 없다. */
    fun permissions(sdk: Int = Build.VERSION.SDK_INT): List<String> = when (this) {
        BLUETOOTH ->
            if (sdk >= 31) {
                listOf(Manifest.permission.BLUETOOTH_SCAN, Manifest.permission.BLUETOOTH_CONNECT)
            } else {
                listOf(Manifest.permission.ACCESS_FINE_LOCATION)
            }
        MICROPHONE -> listOf(Manifest.permission.RECORD_AUDIO)
        NOTIFICATIONS -> if (sdk >= 33) listOf(Manifest.permission.POST_NOTIFICATIONS) else emptyList()
        CALENDAR -> listOf(Manifest.permission.READ_CALENDAR)
    }

    fun granted(context: Context): Boolean =
        permissions().all { context.checkSelfPermission(it) == PackageManager.PERMISSION_GRANTED }
}

enum class Grant {
    GRANTED,
    DENIED,

    /** 더 묻지 못한다. 앱 설정에서만 켤 수 있다. */
    BLOCKED,
}

/** 여럿이면 가장 나쁜 쪽을 따른다. `canAskAgain`은 요청한 뒤의 값이다. */
fun grantOf(results: Map<String, Boolean>, canAskAgain: (String) -> Boolean): Grant {
    val denied = results.filterValues { !it }.keys
    return when {
        denied.isEmpty() -> Grant.GRANTED
        denied.any { !canAskAgain(it) } -> Grant.BLOCKED
        else -> Grant.DENIED
    }
}

/**
 * 권한이 있으면 바로, 없으면 물은 뒤 `onGranted`를 부른다. 거절하면 스낵바로 이유를 알리고, 더 물을 수
 * 없으면 앱 설정으로 가는 길을 붙인다.
 */
@Composable
fun rememberPermission(need: Need, onGranted: () -> Unit): () -> Unit {
    val context = LocalContext.current
    val activity = LocalActivity.current
    val act = LocalUi.current.act
    val launcher = rememberLauncherForActivityResult(RequestMultiplePermissions()) { results ->
        when (grantOf(results) { activity?.shouldShowRequestPermissionRationale(it) == true }) {
            Grant.GRANTED -> onGranted()
            Grant.DENIED -> act.show(need.denied)
            Grant.BLOCKED -> act.show(
                { getString(R.string.permission_blocked, getString(need.denied)) },
                R.string.common_open_settings,
            ) { context.openAppSettings() }
        }
    }
    return {
        if (need.granted(context)) onGranted() else launcher.launch(need.permissions().toTypedArray())
    }
}

/** 화면으로 돌아올 때마다 다시 읽는 시스템 상태. 권한은 앱 밖에서 바뀐다. */
@Composable
fun <T> rememberOnResume(read: () -> T): T {
    var resumes by remember { mutableIntStateOf(0) }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { resumes++ }
    return remember(resumes) { read() }
}

/** 시스템 화면을 연다. 그 화면이 없는 기기면 알린다. */
fun Context.openSystem(act: Act, intent: Intent) {
    try {
        startActivity(intent)
    } catch (_: ActivityNotFoundException) {
        act.show(R.string.common_open_failed)
    }
}

// --- 정확한 알람과 배터리 -----------------------------------------------------

fun Context.canUseExactAlarms(): Boolean =
    Build.VERSION.SDK_INT < 31 || getSystemService(AlarmManager::class.java).canScheduleExactAlarms()

fun Context.exactAlarmSettings(): Intent = if (Build.VERSION.SDK_INT >= 31) {
    Intent(Settings.ACTION_REQUEST_SCHEDULE_EXACT_ALARM, Uri.fromParts("package", packageName, null))
} else {
    Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", packageName, null))
}

/** 제외를 부탁하는 시스템 대화상자를 열고, 끝나면 결과를 알린다. */
@SuppressLint("BatteryLife") // 녹음을 계속하는 것이 이 앱의 본기능이다. 근거는 docs/04 §3.
@Composable
fun rememberBatteryRequest(onDone: () -> Unit = {}): () -> Unit {
    val context = LocalContext.current
    val ui = LocalUi.current
    val launcher = rememberLauncherForActivityResult(StartActivityForResult()) {
        if (isBatteryUnrestricted(context)) {
            ui.act.show(R.string.battery_exempted)
        } else {
            ui.act.show(text(R.string.battery_still_on), R.string.battery_guidance_action) { ui.go(Routes.BATTERY) }
        }
        onDone()
    }
    return {
        val self = Uri.fromParts("package", context.packageName, null)
        try {
            launcher.launch(Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, self))
        } catch (_: ActivityNotFoundException) {
            ui.act.show(R.string.common_open_failed)
            onDone()
        }
    }
}

/**
 * 첫 세션 전에 배터리 최적화를 한 번 안내한 뒤 `action`을 한다. 무엇을 고르든 `action`은 한다.
 * 기기에 연결하면 듣기가 저절로 시작되므로 연결 전에도 쓴다.
 */
@Composable
fun rememberBatteryPrompt(action: () -> Unit): () -> Unit {
    val context = LocalContext.current
    val ui = LocalUi.current
    val settings by ui.data.settings.collectAsStateWithLifecycle()
    var asking by rememberSaveable { mutableStateOf(false) }
    val request = rememberBatteryRequest(action)
    if (asking) {
        AlertDialog(
            onDismissRequest = {
                asking = false
                action()
            },
            title = { Text(stringResource(R.string.battery_prompt_title)) },
            text = { Text(stringResource(R.string.battery_prompt_body)) },
            dismissButton = {
                TextAction(R.string.common_not_now) {
                    asking = false
                    ui.act.show(text(R.string.battery_declined), R.string.battery_guidance_action) { ui.go(Routes.BATTERY) }
                    action()
                }
            },
            confirmButton = {
                TextAction(R.string.common_continue) {
                    asking = false
                    request()
                }
            },
        )
    }
    return {
        if (settings.batteryPromptShown || isBatteryUnrestricted(context)) {
            action()
        } else {
            asking = true
            ui.act.run { ui.data.updateSettings { copy(batteryPromptShown = true) } }
        }
    }
}

/** 권한과 배터리 안내를 거쳐 듣기를 시작한다. 모든 시작 버튼이 이 길을 쓴다. */
@Composable
fun rememberStartListening(source: Source): () -> Unit {
    val session = LocalUi.current.services.session
    val start = rememberBatteryPrompt { session.start(source) }
    return rememberPermission(if (source == Source.PHONE_MIC) Need.MICROPHONE else Need.BLUETOOTH, start)
}

/** 결과를 알리지 않고 한 번 묻는다. */
@Composable
fun rememberQuietPermission(need: Need): () -> Unit {
    val context = LocalContext.current
    val launcher = rememberLauncherForActivityResult(RequestMultiplePermissions()) {}
    return { if (!need.granted(context)) launcher.launch(need.permissions().toTypedArray()) }
}
