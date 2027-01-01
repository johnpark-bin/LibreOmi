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
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.toClipEntry
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import kotlinx.coroutines.launch
import org.libreomi.app.BuildConfig
import org.libreomi.app.R

/** 버전 메타데이터를 `전체 복사`용 평문으로 만든다. */
internal fun formatAboutDetails(appName: String, rows: List<Pair<String, String>>): String =
    rows.joinToString("\n", "$appName\n") { (title, value) -> "$title: $value" }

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
                Modifier.size(Sizes.hero).clip(MaterialTheme.shapes.large),
                Alignment.Center,
            ) {
                // 적응형 아이콘은 108dp 가운데 72dp만 보인다.
                Image(painterResource(R.drawable.ic_launcher_background), null, Modifier.requiredSize(Sizes.hero * 1.5f))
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
                val text = formatAboutDetails(name, rows)
                clipboard.setClipEntry(ClipData.newPlainText(name, text).toClipEntry())
                // Android 13부터는 시스템이 복사했다고 알린다.
                if (Build.VERSION.SDK_INT < 33) act.show(R.string.about_copied)
            }
        }
        LicenseNoticesSection()
    }
}

private data class LicenseNotice(val title: Int, val body: Int, val assetPath: String? = null)

@Composable
private fun LicenseNoticesSection() {
    val context = LocalContext.current
    var opened by remember { mutableStateOf<LicenseNotice?>(null) }
    val notices = remember {
        listOf(
            LicenseNotice(R.string.about_license_tinyasr_title, R.string.about_license_tinyasr_body, "licenses/tinyasr.txt"),
            LicenseNotice(R.string.about_license_cohere_nano_title, R.string.about_license_cohere_nano_body),
            LicenseNotice(R.string.about_license_sensevoice_title, R.string.about_license_sensevoice_body),
            LicenseNotice(R.string.about_license_nemotron_title, R.string.about_license_nemotron_body),
            LicenseNotice(R.string.about_license_gemma_title, R.string.about_license_gemma_body),
            LicenseNotice(R.string.about_license_lucide_title, R.string.about_license_lucide_body, "licenses/lucide.txt"),
        )
    }
    Section(R.string.about_licenses) {
        for (notice in notices) {
            Line(
                stringResource(notice.title),
                stringResource(notice.body),
                onClick = notice.assetPath?.let { { opened = notice } },
            )
        }
    }
    opened?.let { notice ->
        val path = notice.assetPath ?: return@let
        val fallback = stringResource(R.string.about_license_view_failed)
        val text = remember(path, fallback) {
            runCatching { context.assets.open(path).bufferedReader().use { it.readText() } }
                .getOrDefault(fallback)
        }
        AlertDialog(
            onDismissRequest = { opened = null },
            title = { Text(stringResource(notice.title)) },
            text = {
                Text(
                    text,
                    Modifier.verticalScroll(rememberScrollState()),
                    style = MaterialTheme.typography.bodySmall,
                )
            },
            confirmButton = { TextAction(R.string.common_close) { opened = null } },
        )
    }
}
