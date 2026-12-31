package org.libreomi.app.ui

import android.os.Build
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import org.libreomi.app.R
import org.libreomi.app.platform.isBatteryUnrestricted

/**
 * 무엇을 왜 모으고 어디로 보내는지 알린다. 권한은 묻지 않고 상태만 보인다. 첫 실행이면 `onContinue`가 있다.
 *
 * 문안을 바꾸면 docs/08-dev-workflow.md §8도 함께 고친다.
 */
@Composable
fun PrivacyScreen(onContinue: (() -> Unit)? = null) {
    if (onContinue == null) {
        CardScreen(stringResource(R.string.privacy_title)) { Notice() }
        return
    }
    Surface(Modifier.fillMaxSize()) {
        Column(Modifier.safeDrawingPadding().wrapContentWidth().widthIn(max = Sizes.content)) {
            Column(
                Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(Space.l),
                verticalArrangement = Arrangement.spacedBy(Space.m),
            ) {
                Text(
                    stringResource(R.string.privacy_title),
                    Modifier.semantics { heading() },
                    style = MaterialTheme.typography.headlineSmall,
                )
                Notice()
            }
            MainButton(R.string.common_continue, Modifier.fillMaxWidth().padding(Space.l), onClick = onContinue)
        }
    }
}

@Composable
private fun Notice() {
    for ((title, body) in listOf(
        R.string.privacy_collects to R.string.privacy_collects_body,
        R.string.privacy_sends to R.string.privacy_sends_body,
        R.string.privacy_egress to R.string.privacy_egress_body,
        R.string.privacy_stores to R.string.privacy_stores_body,
        R.string.privacy_control to R.string.privacy_control_body,
    )) {
        Section(title) { Text(stringResource(body), Modifier.padding(Space.l)) }
    }
    Permissions()
    Hint(stringResource(R.string.privacy_note))
}

@Composable
private fun Permissions() {
    val context = LocalContext.current
    val act = LocalUi.current.act
    val granted = rememberOnResume { Need.entries.associateWith { it.granted(context) } }
    val exact = rememberOnResume { context.canUseExactAlarms() }
    val battery = rememberOnResume { isBatteryUnrestricted(context) }

    @Composable
    fun status(on: Boolean) = stringResource(if (on) R.string.privacy_granted else R.string.privacy_not_granted)

    @Composable
    fun row(title: Int, body: Int, status: String, onClick: (() -> Unit)? = null) =
        Line(stringResource(title), "$status\n${stringResource(body)}", onClick = onClick)

    val openApp = { context.openAppSettings() }
    Section(R.string.privacy_permissions) {
        val legacy = Build.VERSION.SDK_INT <= 30
        row(
            if (legacy) R.string.privacy_bluetooth_legacy else R.string.privacy_bluetooth,
            if (legacy) R.string.privacy_bluetooth_legacy_body else R.string.privacy_bluetooth_body,
            status(granted.getValue(Need.BLUETOOTH)),
            openApp,
        )
        row(R.string.source_phone, R.string.privacy_microphone_body, status(granted.getValue(Need.MICROPHONE)), openApp)
        if (Build.VERSION.SDK_INT >= 33) {
            row(
                R.string.settings_notifications, R.string.privacy_notifications_body,
                status(granted.getValue(Need.NOTIFICATIONS)), openApp,
            )
        } else {
            row(R.string.settings_notifications, R.string.privacy_notifications_body, stringResource(R.string.privacy_not_needed))
        }
        row(R.string.privacy_service, R.string.privacy_service_body, stringResource(R.string.privacy_automatic))
        row(
            R.string.privacy_calendar,
            R.string.privacy_calendar_body,
            status(granted.getValue(Need.CALENDAR)),
            openApp,
        )
        row(R.string.settings_exact, R.string.privacy_exact_body, status(exact)) {
            context.openSystem(act, context.exactAlarmSettings())
        }
        row(R.string.battery_title, R.string.privacy_battery_body, status(battery), rememberBatteryRequest())
    }
}
