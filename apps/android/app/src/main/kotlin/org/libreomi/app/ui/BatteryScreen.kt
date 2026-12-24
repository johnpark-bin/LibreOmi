package org.libreomi.app.ui

import android.content.ClipData
import android.os.Build
import androidx.annotation.ArrayRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.toClipEntry
import androidx.compose.ui.res.stringArrayResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import org.libreomi.app.R
import org.libreomi.app.platform.isBatteryUnrestricted

/** 제조사마다 다른 배터리 설정. `page`는 dontkillmyapp.com의 경로다. */
enum class Vendor(val shownName: String, val page: String, @param:ArrayRes val steps: Int, vararg val aliases: String) {
    SAMSUNG("Samsung", "samsung", R.array.battery_steps_samsung, "samsung"),
    XIAOMI("Xiaomi (Redmi, POCO)", "xiaomi", R.array.battery_steps_xiaomi, "xiaomi", "redmi", "poco", "blackshark"),
    HUAWEI("Huawei", "huawei", R.array.battery_steps_huawei, "honor", "huawei"),
    ONEPLUS("OnePlus", "oneplus", R.array.battery_steps_oneplus, "oneplus"),
    REALME("realme", "realme", R.array.battery_steps_realme, "realme"),
    OPPO("OPPO", "oppo", R.array.battery_steps_oppo, "oppo"),
    VIVO("vivo", "vivo", R.array.battery_steps_vivo, "vivo"),
    GOOGLE("Google Pixel", "google", R.array.battery_steps_google, "google"),
    OTHER("Android", "general", R.array.battery_steps_other),
    ;

    companion object {
        fun of(manufacturer: String?): Vendor {
            val name = manufacturer.orEmpty().trim().lowercase()
            return entries.find { vendor -> vendor.aliases.any { it in name } } ?: OTHER
        }
    }
}

@Composable
fun BatteryScreen() {
    val ui = LocalUi.current
    val context = LocalContext.current
    val clipboard = LocalClipboard.current
    val scope = rememberCoroutineScope()
    val vendor = Vendor.of(Build.MANUFACTURER)
    val exempt = rememberOnResume { isBatteryUnrestricted(context) }
    val url = "https://dontkillmyapp.com/${vendor.page}"
    CardScreen(stringResource(R.string.settings_background)) {
        Hint(stringResource(R.string.battery_about))
        Section(R.string.battery_title) {
            Line(
                stringResource(if (exempt) R.string.battery_exempt else R.string.battery_active),
                if (exempt) null else stringResource(R.string.battery_request_hint),
                onClick = if (exempt) null else rememberBatteryRequest(),
            )
        }
        Section(R.string.battery_steps) {
            Column(Modifier.padding(16.dp), Arrangement.spacedBy(8.dp)) {
                Hint(vendor.shownName)
                stringArrayResource(vendor.steps).forEachIndexed { index, step -> Text("${index + 1}. $step") }
            }
        }
        Section(R.string.battery_more) {
            Column(Modifier.padding(16.dp), Arrangement.spacedBy(8.dp)) {
                Hint(url)
                SideButton(R.string.battery_copy) {
                    scope.launch {
                        clipboard.setClipEntry(ClipData.newPlainText("url", url).toClipEntry())
                        // Android 13부터는 시스템이 복사했다고 알린다.
                        if (Build.VERSION.SDK_INT < 33) ui.act.show(R.string.battery_copied)
                    }
                }
            }
        }
    }
}
