package org.libreomi.app.ui

import android.content.ActivityNotFoundException
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts.OpenDocumentTree
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.libreomi.app.R
import uniffi.weft.Job
import uniffi.weft.PathRuleException
import uniffi.weft.PathRuleKind
import uniffi.weft.Settings
import uniffi.weft.defaultPathRule
import uniffi.weft.previewPathRule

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
            NoticeCard(R.drawable.ic_info, stringResource(R.string.notes_off), MaterialTheme.colorScheme.primary)
            MainButton(R.string.notes_pick, Modifier.fillMaxWidth(), onClick = pick)
            return@CardScreen
        }
        val shown = name
        if (shown != null && shown.getOrNull() == null) {
            NoticeCard(
                R.drawable.ic_triangle_exclamation_point,
                stringResource(R.string.failure_no_folder),
                MaterialTheme.colorScheme.error,
                stringResource(R.string.notes_lost_hint),
            )
        }
        AppCard {
            Column(Modifier.padding(Space.l), Arrangement.spacedBy(Space.s)) {
                Text(stringResource(R.string.notes_folder), style = MaterialTheme.typography.titleMedium)
                Hint(shown?.getOrNull() ?: stringResource(if (shown == null) R.string.common_loading else R.string.common_unknown))
                SideButton(R.string.notes_change, Modifier.fillMaxWidth(), onClick = pick)
            }
        }
        NoteStatus(jobs)
        Section(R.string.notes_layout) {
            SwitchLine(
                stringResource(R.string.notes_daily),
                stringResource(R.string.notes_daily_hint),
                settings.dailyNotes,
            ) { on -> ui.act.run { ui.data.updateSettings { copy(dailyNotes = on) } } }
            PathRuleField(R.string.notes_path, PathRuleKind.CONVERSATION, settings.notePathRule) { copy(notePathRule = it) }
            if (settings.dailyNotes) {
                PathRuleField(R.string.notes_daily_path, PathRuleKind.DAILY, settings.dailyPathRule) { copy(dailyPathRule = it) }
            }
        }
        Hint(stringResource(R.string.notes_path_hint))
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

/** 경로 틀. 저장하기 전에 예시나 틀린 이유를 보인다. 기본값은 빈 값으로 저장한다. */
@Composable
private fun PathRuleField(@StringRes label: Int, kind: PathRuleKind, saved: String, change: Settings.(String) -> Settings) {
    val ui = LocalUi.current
    val default = remember(kind) { defaultPathRule(kind) }
    val current = saved.ifEmpty { default }
    var draft by rememberSaveable(saved) { mutableStateOf(current) }
    val title = stringResource(R.string.notes_path_sample_title)
    val preview = remember(draft, title) { runCatching { previewPathRule(kind, draft, title) } }
    val problem = preview.exceptionOrNull() as? PathRuleException
    val save: (String) -> Unit = { rule ->
        ui.act.run { ui.data.updateSettings { change(rule.takeIf { it != default }.orEmpty()) } }
    }
    Column(Modifier.padding(horizontal = Space.l, vertical = Space.s)) {
        OutlinedTextField(
            draft,
            { draft = it },
            Modifier.fillMaxWidth(),
            label = { Text(stringResource(label)) },
            supportingText = { Text(problem?.message() ?: stringResource(R.string.notes_path_example, preview.getOrDefault(""))) },
            isError = problem != null,
            keyboardOptions = KeyboardOptions(autoCorrectEnabled = false),
        )
        FlowRow {
            val rule = draft.trim()
            if (rule != current) TextAction(R.string.common_save, enabled = problem == null && rule.isNotEmpty()) { save(rule) }
            if (current != default) TextAction(R.string.notes_path_reset) { save(default) }
        }
    }
}

@Composable
private fun PathRuleException.message(): String = when (this) {
    is PathRuleException.Absolute -> stringResource(R.string.path_absolute)
    is PathRuleException.EmptyPart -> stringResource(R.string.path_empty_part)
    is PathRuleException.BadPart -> stringResource(R.string.path_bad_part, part)
    is PathRuleException.UnknownToken -> stringResource(R.string.path_unknown_token, token)
    is PathRuleException.ForbiddenCharacter -> stringResource(R.string.path_forbidden_character, character)
    is PathRuleException.TooLong -> stringResource(R.string.path_too_long, part)
    is PathRuleException.MissingDate -> stringResource(R.string.path_missing_date, token)
    is PathRuleException.NotForDaily -> stringResource(R.string.path_not_for_daily, token)
}

@Composable
private fun NoteStatus(jobs: List<Job>) {
    val ui = LocalUi.current
    val failed = jobs.filter { it.lastError != null }
    val conflicts = failed.filter { it.lastError == "note was edited outside the app" }
    var confirmOverwrite by rememberSaveable { mutableStateOf(false) }
    when {
        failed.isNotEmpty() -> {
            // 이유가 여럿이면 종류마다 한 줄씩 보인다.
            val reasons = failed.mapNotNull { it.problem() }.distinct().map { stringResource(it.text) }.distinct()
            NoticeCard(
                R.drawable.ic_triangle_exclamation_point,
                stringResource(R.string.notes_failed, failed.size),
                detail = reasons.joinToString("\n"),
            ) {
                TextAction(R.string.common_view) { ui.go(Routes.QUEUE) }
                TextAction(R.string.common_retry) { ui.act.run { ui.data.io { retryJobs() } } }
                if (conflicts.isNotEmpty()) {
                    TextAction(R.string.notes_conflict_skip_all) {
                        ui.act.run(R.string.notes_conflict_skipped) {
                            ui.data.io { resolveVaultConflictsSkip() }
                        }
                    }
                    TextAction(R.string.notes_conflict_overwrite_all, danger = true) {
                        confirmOverwrite = true
                    }
                }
            }
        }
        jobs.isNotEmpty() -> NoticeCard(
            R.drawable.ic_hourglass,
            stringResource(R.string.notes_writing, jobs.size),
            MaterialTheme.colorScheme.primary,
        )
        else -> NoticeCard(R.drawable.ic_circle_check, stringResource(R.string.notes_ok), MaterialTheme.colorScheme.ok)
    }
    if (confirmOverwrite) {
        ConfirmDialog(
            stringResource(R.string.notes_conflict_overwrite_all),
            stringResource(R.string.notes_conflict_overwrite_body, conflicts.size),
            R.string.notes_conflict_overwrite_all,
            onDismiss = { confirmOverwrite = false },
        ) {
            ui.act.run(R.string.notes_conflict_overwriting) {
                ui.data.io { resolveVaultConflictsOverwrite() }
            }
        }
    }
}
