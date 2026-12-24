package org.libreomi.app.ui

import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.HourglassTop
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import org.libreomi.app.R
import uniffi.libreomi.Job
import uniffi.libreomi.Source
import uniffi.libreomi.Topic
import uniffi.libreomi.WaitingRecording

@Composable
fun rememberJobs(): LoadModel<List<Job>> {
    val data = LocalUi.current.data
    return rememberLoad("jobs") { data.watch(Topic.JOBS) { jobs() } }
}

@StringRes
fun Job.label(): Int = when (kind) {
    "transcribe" -> R.string.queue_transcribe
    "summarize" -> R.string.queue_summarize
    else -> R.string.queue_note
}

/** 손봐야 하는 것부터, 그다음 곧 할 것부터. */
fun queueOrder(jobs: List<Job>): List<Job> = jobs.sortedWith(compareBy({ !it.held }, { it.nextAttemptAt }))

private class Queue(val jobs: List<Job>, val titles: Map<String, String>, val recordings: Map<String, WaitingRecording>)

@Composable
fun QueueScreen() {
    val ui = LocalUi.current
    var deleting by rememberSaveable { mutableStateOf<String?>(null) }
    val model = rememberLoad("queue") {
        ui.data.watch(Topic.JOBS, Topic.CONVERSATIONS) {
            Queue(
                queueOrder(jobs()),
                conversations("", UInt.MAX_VALUE, 0u).associate { it.id to it.title },
                recordings().associateBy { it.id },
            )
        }
    }
    Screen(stringResource(R.string.queue_title)) { padding ->
        Column(Modifier.padding(padding)) {
            LoadContent(model) { queue ->
                if (queue.jobs.isEmpty()) {
                    Placeholder(
                        Icons.Default.CheckCircle,
                        stringResource(R.string.queue_empty),
                        stringResource(R.string.queue_empty_hint),
                    )
                } else {
                    LazyColumn(
                        Modifier.fillMaxSize(),
                        contentPadding = PaddingValues(16.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        item {
                            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                Hint(stringResource(R.string.queue_about))
                                MainButton(R.string.queue_retry_all, Modifier.fillMaxWidth()) {
                                    ui.act.run(R.string.queue_retrying) { ui.data.io { retryJobs() } }
                                }
                            }
                        }
                        items(queue.jobs, key = { it.id }) { job ->
                            JobCard(job, queue.titles[job.target], queue.recordings[job.target]) { deleting = job.target }
                        }
                    }
                }
            }
        }
    }
    deleting?.let { id ->
        ConfirmDialog(
            stringResource(R.string.queue_delete_title),
            stringResource(R.string.queue_delete_body),
            R.string.common_delete,
            onDismiss = { deleting = null },
        ) { ui.act.run(R.string.common_deleted) { ui.data.io { deleteRecording(id) } } }
    }
}

@Composable
private fun JobCard(job: Job, title: String?, recording: WaitingRecording?, onDelete: () -> Unit) = AppCard {
    val problem = job.problem()
    Row(Modifier.padding(16.dp), Arrangement.spacedBy(12.dp)) {
        Icon(
            if (job.held) Icons.Default.Warning else Icons.Default.HourglassTop,
            null,
            tint = if (job.held) WarnColor else MaterialTheme.colorScheme.primary,
        )
        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(stringResource(job.label()), style = MaterialTheme.typography.titleMedium)
            if (recording != null) {
                val at = Clock(LocalResources.current).full(recording.startedAt)
                val shown = if (recording.source == Source.SDCARD) stringResource(R.string.date_estimated, at) else at
                Hint("$shown · ${stringResource(recording.source.label())}")
            }
            if (title != null) Hint(title.ifBlank { stringResource(R.string.untitled) })
            if (problem != null) {
                Text(stringResource(problem.text))
                problem.detail?.let { Hint(it) }
            }
            Hint(
                when {
                    job.held -> stringResource(R.string.queue_held)
                    job.attempts > 0u -> stringResource(
                        R.string.queue_next,
                        Clock(LocalResources.current).due(job.nextAttemptAt),
                        job.attempts.toInt(),
                    )
                    else -> stringResource(R.string.queue_waiting)
                },
            )
        }
    }
    if (recording != null) Actions { TextAction(R.string.queue_delete, danger = true, onClick = onDelete) }
}
