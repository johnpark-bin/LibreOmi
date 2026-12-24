package org.libreomi.app.ui

import android.content.ActivityNotFoundException
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts.OpenDocumentTree
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.HourglassTop
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.libreomi.app.R
import uniffi.libreomi.Job

private const val NOTE = "note"

@Composable
fun NotesScreen() {
    val ui = LocalUi.current
    val vault = ui.services.vault
    val settings by ui.data.settings.collectAsStateWithLifecycle()
    val folder = settings.vaultFolder
    val jobs = rememberJobs().valueOrNull().orEmpty().filter { it.kind == NOTE }
    var turningOff by rememberSaveable { mutableStateOf(false) }
    // 앱을 떠난 사이 폴더가 사라졌을 수 있다.
    val visit = rememberOnResume { Any() }
    val name by produceState<Result<String?>?>(null, folder, visit) {
        value = withContext(Dispatchers.IO) { Result.success(vault.displayName(folder)) }
    }
    val picker = rememberLauncherForActivityResult(OpenDocumentTree()) { uri: Uri? ->
        if (uri != null) {
            ui.act.run {
                val saved = withContext(Dispatchers.IO) { runCatching { vault.persist(uri) }.getOrNull() }
                when (saved) {
                    null -> ui.act.show(R.string.notes_pick_failed)
                    // 같은 폴더를 다시 골랐으면 설정은 그대로다. 멈춘 쓰기만 다시 한다.
                    folder -> ui.data.io { retryJobs() }
                    else -> ui.data.updateSettings { copy(vaultFolder = saved) }
                }
            }
        }
    }
    val pick = {
        try {
            picker.launch(folder.takeIf { it.isNotEmpty() }?.let(Uri::parse))
        } catch (_: ActivityNotFoundException) {
            ui.act.show(R.string.common_open_failed)
        }
    }

    CardScreen(stringResource(R.string.notes_title)) {
        Hint(stringResource(R.string.notes_about))
        if (folder.isEmpty()) {
            NoticeCard(Icons.Default.Info, stringResource(R.string.notes_off))
            MainButton(R.string.notes_pick, Modifier.fillMaxWidth(), onClick = pick)
            return@CardScreen
        }
        val shown = name
        if (shown != null && shown.getOrNull() == null) {
            NoticeCard(
                Icons.Default.Warning,
                stringResource(R.string.failure_no_folder),
                MaterialTheme.colorScheme.error,
                stringResource(R.string.notes_lost_hint),
            )
        }
        AppCard {
            Column(Modifier.padding(16.dp), Arrangement.spacedBy(8.dp)) {
                Text(stringResource(R.string.notes_folder), style = MaterialTheme.typography.titleMedium)
                Hint(shown?.getOrNull() ?: stringResource(if (shown == null) R.string.common_loading else R.string.common_unknown))
                SideButton(R.string.notes_change, Modifier.fillMaxWidth(), onClick = pick)
            }
        }
        NoteStatus(jobs)
        MainButton(R.string.notes_export, Modifier.fillMaxWidth()) {
            ui.act.run(R.string.notes_export_started) { ui.data.io { exportNotes() } }
        }
        Hint(stringResource(R.string.notes_export_hint))
        TextAction(R.string.notes_turn_off, danger = true) { turningOff = true }
    }
    if (turningOff) {
        ConfirmDialog(
            stringResource(R.string.notes_turn_off),
            stringResource(R.string.notes_turn_off_body),
            R.string.notes_turn_off,
            onDismiss = { turningOff = false },
        ) { ui.act.run { ui.data.updateSettings { copy(vaultFolder = "") } } }
    }
}

@Composable
private fun NoteStatus(jobs: List<Job>) {
    val ui = LocalUi.current
    val failed = jobs.filter { it.lastError != null }
    when {
        failed.isNotEmpty() -> {
            // 이유가 여럿이면 종류마다 한 줄씩 보인다.
            val reasons = failed.mapNotNull { it.problem() }.distinct().map { stringResource(it.text) }.distinct()
            NoticeCard(
                Icons.Default.Warning,
                stringResource(R.string.notes_failed, failed.size),
                detail = reasons.joinToString("\n"),
            ) {
                TextAction(R.string.common_view) { ui.go(Routes.QUEUE) }
                TextAction(R.string.common_retry) { ui.act.run { ui.data.io { retryJobs() } } }
            }
        }
        jobs.isNotEmpty() -> NoticeCard(
            Icons.Default.HourglassTop,
            stringResource(R.string.notes_writing, jobs.size),
            MaterialTheme.colorScheme.primary,
        )
        else -> NoticeCard(Icons.Default.CheckCircle, stringResource(R.string.notes_ok), OkColor)
    }
}
