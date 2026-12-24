package org.libreomi.app.ui

import android.content.ActivityNotFoundException
import android.content.ContentResolver
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts.CreateDocument
import androidx.activity.result.contract.ActivityResultContracts.OpenDocument
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.compose.viewModel
import java.io.IOException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import org.libreomi.app.AppData
import org.libreomi.app.R
import uniffi.libreomi.BackupCounts
import uniffi.libreomi.CoreException
import uniffi.libreomi.ImportMode
import uniffi.libreomi.ImportReport
import uniffi.libreomi.backupFileName
import uniffi.libreomi.inspectBackup

sealed interface BackupStep {
    data object Idle : BackupStep
    data class Working(val text: Int) : BackupStep
    data class Choosing(val json: String, val counts: BackupCounts) : BackupStep

    /** 있던 것을 모두 지우기 전에 한 번 더 묻는다. */
    data class ConfirmingReplace(val json: String, val counts: BackupCounts) : BackupStep
    data class Imported(val report: ImportReport) : BackupStep
    data class Failed(val problem: Problem) : BackupStep
}

/** 화면을 돌리거나 떠나도 가져오기가 이어지게 한다. */
class BackupModel(private val data: AppData, private val act: Act) : ViewModel() {
    val step = MutableStateFlow<BackupStep>(BackupStep.Idle)

    private fun work(text: Int, unreadable: Int, block: suspend () -> BackupStep) {
        step.value = BackupStep.Working(text)
        viewModelScope.launch {
            step.value = try {
                block()
            } catch (e: CancellationException) {
                throw e
            } catch (e: CoreException) {
                BackupStep.Failed(e.problem())
            } catch (_: IOException) {
                BackupStep.Failed(Problem(unreadable))
            } catch (_: SecurityException) {
                BackupStep.Failed(Problem(unreadable))
            }
        }
    }

    /** 사용자가 고른 곳에 바로 쓴다. 앱 안에 평문 사본을 남기지 않는다. */
    fun export(resolver: ContentResolver, target: Uri) = work(R.string.backup_exporting, R.string.backup_write_failed) {
        data.io {
            val json = exportBackup()
            (resolver.openOutputStream(target, "wt") ?: throw IOException("no stream")).use { it.write(json.toByteArray()) }
        }
        act.show(R.string.backup_exported)
        BackupStep.Idle
    }

    fun open(resolver: ContentResolver, source: Uri) = work(R.string.backup_reading, R.string.backup_read_failed) {
        data.io {
            val json = (resolver.openInputStream(source) ?: throw IOException("no stream")).use { it.readBytes().decodeToString() }
            BackupStep.Choosing(json, inspectBackup(json))
        }
    }

    fun import(json: String, mode: ImportMode) = work(R.string.backup_importing, R.string.backup_read_failed) {
        BackupStep.Imported(data.io { importBackup(json, mode) })
    }

    fun close() {
        step.value = BackupStep.Idle
    }
}

@Composable
fun BackupLines() {
    val ui = LocalUi.current
    val resolver = LocalContext.current.contentResolver
    val model = viewModel { BackupModel(ui.data, ui.act) }
    val step by model.step.collectAsStateWithLifecycle()
    val save = rememberLauncherForActivityResult(CreateDocument("application/json")) { it?.let { uri -> model.export(resolver, uri) } }
    val open = rememberLauncherForActivityResult(OpenDocument()) { it?.let { uri -> model.open(resolver, uri) } }

    fun launch(block: () -> Unit) = try {
        block()
    } catch (_: ActivityNotFoundException) {
        ui.act.show(R.string.common_open_failed)
    }
    Line(stringResource(R.string.backup_export), stringResource(R.string.backup_export_hint), R.drawable.ic_upload, onClick = {
        launch { save.launch(backupFileName()) }
    })
    Line(stringResource(R.string.backup_import), stringResource(R.string.backup_import_hint), R.drawable.ic_download, onClick = {
        // 파일 관리자마다 JSON의 형식을 다르게 알린다. 내용은 코어가 확인한다.
        launch { open.launch(arrayOf("*/*")) }
    })
    BackupDialog(step, model)
}

@Composable
private fun BackupDialog(step: BackupStep, model: BackupModel) {
    when (step) {
        BackupStep.Idle -> Unit
        is BackupStep.Working -> AlertDialog(
            onDismissRequest = {},
            title = { Text(stringResource(step.text)) },
            text = { LinearProgressIndicator() },
            confirmButton = {},
        )
        is BackupStep.Choosing -> AlertDialog(
            onDismissRequest = model::close,
            title = { Text(stringResource(R.string.backup_import)) },
            text = {
                Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(Space.s)) {
                    Text(step.counts.describe())
                    Hint(stringResource(R.string.backup_mode_hint))
                    MainButton(R.string.backup_merge) { model.import(step.json, ImportMode.MERGE) }
                    TextAction(R.string.backup_replace, danger = true) {
                        model.step.value = BackupStep.ConfirmingReplace(step.json, step.counts)
                    }
                }
            },
            confirmButton = { TextAction(R.string.common_cancel, onClick = model::close) },
        )
        is BackupStep.ConfirmingReplace -> AlertDialog(
            onDismissRequest = model::close,
            title = { Text(stringResource(R.string.backup_replace_title)) },
            text = { Text(stringResource(R.string.backup_replace_body), Modifier.verticalScroll(rememberScrollState())) },
            dismissButton = { TextAction(R.string.common_cancel, onClick = model::close) },
            confirmButton = {
                TextAction(R.string.backup_replace_confirm, danger = true) { model.import(step.json, ImportMode.REPLACE) }
            },
        )
        is BackupStep.Imported -> AlertDialog(
            onDismissRequest = model::close,
            title = { Text(stringResource(R.string.backup_imported)) },
            text = {
                Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(Space.s)) {
                    val report = step.report
                    Text(
                        stringResource(
                            R.string.backup_report,
                            report.inserted.toInt(), report.updated.toInt(), report.skipped.toInt(),
                        ),
                    )
                    if (report.errors.isNotEmpty()) {
                        Hint(stringResource(R.string.backup_skipped_reasons))
                        report.errors.forEach { Hint(it) }
                    }
                }
            },
            confirmButton = { TextAction(R.string.common_close, onClick = model::close) },
        )
        is BackupStep.Failed -> AlertDialog(
            onDismissRequest = model::close,
            title = { Text(stringResource(R.string.backup_failed)) },
            text = {
                Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(Space.s)) {
                    Text(stringResource(step.problem.text))
                    step.problem.detail?.let { Hint(it) }
                }
            },
            confirmButton = { TextAction(R.string.common_close, onClick = model::close) },
        )
    }
}

@Composable
private fun BackupCounts.describe(): String = listOf(
    stringResource(R.string.backup_conversations, conversations.toInt()),
    stringResource(R.string.backup_memories, memories.toInt()),
    stringResource(R.string.backup_tasks, tasks.toInt()),
    stringResource(R.string.backup_chat, chatMessages.toInt()),
).joinToString("\n")
