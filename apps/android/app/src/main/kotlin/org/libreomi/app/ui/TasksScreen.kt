package org.libreomi.app.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DatePicker
import androidx.compose.material3.DatePickerDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TimeInput
import androidx.compose.material3.rememberDatePickerState
import androidx.compose.material3.rememberTimePickerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import java.time.Instant
import java.time.LocalDate
import java.time.LocalTime
import java.time.ZoneId
import java.time.ZoneOffset
import java.time.ZonedDateTime
import org.libreomi.app.R
import uniffi.libreomi.Task
import uniffi.libreomi.Topic

/** 기한이 있는 것을 가까운 것부터, 나머지는 새것부터. */
fun pendingOrder(tasks: List<Task>): List<Task> =
    tasks.filter { !it.isCompleted }.sortedWith(compareBy<Task, Long?>(nullsLast()) { it.dueDate }.thenByDescending { it.createdAt })

/** 고른 날짜(달력은 UTC 자정을 준다)와 시각을 기기 시간대의 시점으로 바꾼다. */
fun dueAt(dateUtcMs: Long, hour: Int, minute: Int, zone: ZoneId = ZoneId.systemDefault()): Long {
    val date = Instant.ofEpochMilli(dateUtcMs).atZone(ZoneOffset.UTC).toLocalDate()
    return ZonedDateTime.of(date, LocalTime.of(hour, minute), zone).toInstant().toEpochMilli()
}

fun dateUtcMs(date: LocalDate): Long = date.atStartOfDay(ZoneOffset.UTC).toInstant().toEpochMilli()

@Composable
fun TasksScreen() {
    val ui = LocalUi.current
    val model = rememberLoad("tasks") { ui.data.watch(Topic.TASKS) { tasks() } }
    var editing by rememberSaveable { mutableStateOf<String?>(null) }
    var deleting by rememberSaveable { mutableStateOf<String?>(null) }
    val tasks = model.valueOrNull().orEmpty()

    Screen(
        stringResource(R.string.tab_tasks),
        canGoBack = false,
        floating = { AddButton(R.string.tasks_add) { editing = "" } },
    ) { padding ->
        Column(Modifier.padding(padding)) {
            LoadContent(model) { all ->
                if (all.isEmpty()) {
                    Placeholder(
                        Icons.Default.CheckCircle,
                        stringResource(R.string.tasks_empty),
                        stringResource(R.string.tasks_empty_hint),
                    )
                } else {
                    val row: @Composable (Task) -> Unit = { task ->
                        SwipeToDelete({ deleting = task.id }) {
                            TaskCard(task, { editing = task.id }, { deleting = task.id })
                        }
                    }
                    LazyColumn(
                        Modifier.fillMaxSize(),
                        contentPadding = ListPadding,
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        group(R.string.tasks_pending, pendingOrder(all), row)
                        group(R.string.tasks_completed, all.filter { it.isCompleted }, row)
                    }
                }
            }
        }
    }
    editing?.let { id ->
        val old = tasks.find { it.id == id }
        if (id.isEmpty() || old != null) TaskDialog(old) { editing = null }
    }
    deleting?.let { id ->
        ConfirmDialog(
            stringResource(R.string.tasks_delete_title),
            tasks.find { it.id == id }?.title.orEmpty(),
            R.string.common_delete,
            onDismiss = { deleting = null },
        ) { ui.act.run(R.string.common_deleted) { ui.data.io { deleteTask(id) } } }
    }
}

private fun LazyListScope.group(title: Int, tasks: List<Task>, row: @Composable (Task) -> Unit) {
    if (tasks.isEmpty()) return
    item(title) {
        Text(
            stringResource(R.string.tasks_group, stringResource(title), tasks.size),
            Modifier.padding(start = 4.dp, top = 8.dp).semantics { heading() },
            color = MaterialTheme.colorScheme.primary,
            style = MaterialTheme.typography.titleSmall,
        )
    }
    items(tasks, key = { it.id }) { row(it) }
}

@Composable
private fun TaskCard(task: Task, onEdit: () -> Unit, onDelete: () -> Unit) {
    val ui = LocalUi.current
    val now = System.currentTimeMillis()
    AppCard {
        Row(
            Modifier.fillMaxWidth()
                .toggleable(task.isCompleted, role = Role.Checkbox) { done ->
                    ui.act.run { ui.data.io { setTaskCompleted(task.id, done) } }
                }
                .heightIn(min = 56.dp).padding(start = 16.dp, end = 16.dp, top = 12.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Checkbox(task.isCompleted, null)
            Column(Modifier.weight(1f)) {
                Text(
                    task.title,
                    textDecoration = if (task.isCompleted) TextDecoration.LineThrough else null,
                    color = MaterialTheme.colorScheme.run { if (task.isCompleted) onSurfaceVariant else onSurface },
                )
                task.description?.takeIf { it.isNotBlank() }?.let { Hint(it) }
            }
        }
        Row(Modifier.padding(start = 52.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                task.dueDate?.let { due ->
                    val at = Clock(LocalResources.current, now).due(due)
                    if (!task.isCompleted && due < now) {
                        Hint(stringResource(R.string.tasks_overdue, at), color = MaterialTheme.colorScheme.error)
                    } else {
                        Hint(at)
                    }
                }
            }
            IconAction(Icons.Default.Edit, R.string.common_edit, onClick = onEdit)
            IconAction(Icons.Default.Delete, R.string.common_delete, onClick = onDelete)
        }
    }
}

@Composable
private fun TaskDialog(old: Task?, onDismiss: () -> Unit) {
    val ui = LocalUi.current
    var title by rememberSaveable { mutableStateOf(old?.title.orEmpty()) }
    var description by rememberSaveable { mutableStateOf(old?.description.orEmpty()) }
    var due by rememberSaveable { mutableStateOf(old?.dueDate) }
    var picking by rememberSaveable { mutableStateOf(false) }
    if (picking) {
        DuePicker(due, { picking = false }) {
            due = it
            picking = false
        }
        return
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(if (old == null) R.string.tasks_add else R.string.tasks_edit)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(12.dp)) {
                OutlinedTextField(title, { title = it }, label = { Text(stringResource(R.string.field_title)) })
                OutlinedTextField(description, { description = it }, label = { Text(stringResource(R.string.tasks_field_description)) })
                Text(due?.let { Clock(LocalResources.current).due(it) } ?: stringResource(R.string.tasks_no_due))
                FlowRow {
                    TextAction(if (due == null) R.string.tasks_set_due else R.string.tasks_change_due) { picking = true }
                    if (due != null) TextAction(R.string.tasks_clear_due) { due = null }
                }
                Hint(stringResource(R.string.tasks_due_hint))
            }
        },
        dismissButton = { TextAction(R.string.common_cancel, onClick = onDismiss) },
        confirmButton = {
            TextAction(R.string.common_save, enabled = title.isNotBlank()) {
                onDismiss()
                ui.act.run(R.string.common_saved) {
                    ui.data.io { saveTask(old?.id, title.trim(), description.trim().ifEmpty { null }, due) }
                }
            }
        },
    )
}

/** 날짜를 고른 뒤 시각을 고른다. 처음 값은 내일 오전 9시다. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun DuePicker(initial: Long?, onDismiss: () -> Unit, onPick: (Long) -> Unit) {
    val start = initial?.let { Instant.ofEpochMilli(it).atZone(ZoneId.systemDefault()) }
    val date = rememberDatePickerState(dateUtcMs(start?.toLocalDate() ?: LocalDate.now().plusDays(1)))
    val time = rememberTimePickerState(start?.hour ?: 9, start?.minute ?: 0, is24Hour = true)
    var dated by rememberSaveable { mutableStateOf(false) }
    if (!dated) {
        DatePickerDialog(
            onDismissRequest = onDismiss,
            dismissButton = { TextAction(R.string.common_cancel, onClick = onDismiss) },
            confirmButton = {
                TextAction(R.string.common_next, enabled = date.selectedDateMillis != null) { dated = true }
            },
        ) { DatePicker(date, Modifier.verticalScroll(rememberScrollState())) }
    } else {
        AlertDialog(
            onDismissRequest = onDismiss,
            title = { Text(stringResource(R.string.tasks_time)) },
            text = { TimeInput(time) },
            dismissButton = { TextAction(R.string.common_cancel, onClick = onDismiss) },
            confirmButton = {
                TextAction(R.string.common_done) { date.selectedDateMillis?.let { onPick(dueAt(it, time.hour, time.minute)) } }
            },
        )
    }
}
