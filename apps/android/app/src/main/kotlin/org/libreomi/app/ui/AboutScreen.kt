package org.libreomi.app.ui

import android.content.ClipData
import android.os.Build
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.layout.size
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.toClipEntry
import androidx.compose.ui.res.colorResource
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import kotlinx.coroutines.launch
import org.libreomi.app.BuildConfig
import org.libreomi.app.R

/** 어느 빌드인지 알려 준다. 문제를 알릴 때 통째로 복사한다. */
@Composable
fun AboutScreen() {
    val act = LocalUi.current.act
    val clipboard = LocalClipboard.current
    val scope = rememberCoroutineScope()
    val name = stringResource(R.string.app_name)
    val rows = listOf(
        stringResource(R.string.settings_version) to "${BuildConfig.VERSION_NAME} (${BuildConfig.VERSION_CODE})",
        stringResource(R.string.about_build) to BuildConfig.BUILD,
        stringResource(R.string.about_app_id) to "${BuildConfig.APPLICATION_ID} (${BuildConfig.BUILD_TYPE})",
        stringResource(R.string.about_android) to "${Build.VERSION.RELEASE} (API ${Build.VERSION.SDK_INT})",
        stringResource(R.string.about_phone) to "${Build.MANUFACTURER} ${Build.MODEL}",
    ).filter { it.second.isNotEmpty() }
    CardScreen(stringResource(R.string.about_title)) {
        Column(
            Modifier.fillMaxWidth().padding(vertical = Space.l),
            Arrangement.spacedBy(Space.s),
            Alignment.CenterHorizontally,
        ) {
            Box(
                Modifier.size(Sizes.hero).clip(MaterialTheme.shapes.large).background(colorResource(R.color.ic_launcher_background)),
                Alignment.Center,
            ) {
                // 적응형 아이콘은 108dp 가운데 72dp만 보인다.
                Image(painterResource(R.drawable.ic_launcher_foreground), null, Modifier.requiredSize(Sizes.hero * 1.5f))
            }
            Text(name, style = MaterialTheme.typography.headlineSmall)
            Text(stringResource(R.string.about_body), textAlign = TextAlign.Center)
        }
        Section(R.string.settings_about) {
            for ((title, value) in rows) Line(title, value)
        }
        SideButton(R.string.about_copy, Modifier.fillMaxWidth()) {
            scope.launch {
                val text = rows.joinToString("\n", "$name\n") { (title, value) -> "$title: $value" }
                clipboard.setClipEntry(ClipData.newPlainText(name, text).toClipEntry())
                // Android 13부터는 시스템이 복사했다고 알린다.
                if (Build.VERSION.SDK_INT < 33) act.show(R.string.about_copied)
            }
        }
    }
}
