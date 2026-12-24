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

/** 말을 찾지 못해 멈춘 녹음. 한꺼번에 지울 수 있다. */
fun silentRecordings(jobs: List<Job>): List<String> =
    jobs.filter { it.held && it.problem()?.text == R.string.queue_no_speech }.map { it.target }

private class Queue(val jobs: List<Job>, val titles: Map<String, String>, val recordings: Map<String, WaitingRecording>)

@Composable
fun QueueScreen() {
    val ui = LocalUi.current
    var deleting by rememberSaveable { mutableStateOf<String?>(null) }
    // 확인 창을 연 때의 목록만 지운다. 그 사이에 멈춘 녹음은 남는다.
    var deletingSilent by rememberSaveable { mutableStateOf(emptyList<String>()) }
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
                        R.drawable.ic_circle_check,
                        stringResource(R.string.queue_empty),
                        stringResource(R.string.queue_empty_hint),
                    )
                } else {
                    LazyColumn(
                        Modifier.fillMaxSize(),
                        contentPadding = PaddingValues(Space.l),
                        verticalArrangement = Arrangement.spacedBy(Space.s),
                    ) {
                        item {
                            Column(verticalArrangement = Arrangement.spacedBy(Space.s)) {
                                Hint(stringResource(R.string.queue_about))
                                MainButton(R.string.queue_retry_all, Modifier.fillMaxWidth()) {
                                    ui.act.run(R.string.queue_retrying) { ui.data.io { retryJobs() } }
                                }
                                val silent = silentRecordings(queue.jobs)
                                if (silent.size > 1) {
                                    TextAction(R.string.queue_delete_silent, danger = true) { deletingSilent = silent }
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
    if (deletingSilent.isNotEmpty()) {
        val ids = deletingSilent
        ConfirmDialog(
            stringResource(R.string.queue_delete_silent_title, ids.size),
            stringResource(R.string.queue_delete_silent_body),
            R.string.common_delete,
            onDismiss = { deletingSilent = emptyList() },
        ) {
            ui.act.run(R.string.common_deleted) {
                ui.data.io {
                    // 확인하는 사이에 다시 시도한 것은 지우지 않는다.
                    val still = silentRecordings(jobs()).toSet()
                    ids.filter { it in still }.forEach { deleteRecording(it) }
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
    Row(Modifier.padding(Space.l), Arrangement.spacedBy(Space.m)) {
        AppIcon(
            if (job.held) R.drawable.ic_triangle_exclamation_point else R.drawable.ic_hourglass,
            null,
            tint = if (job.held) MaterialTheme.colorScheme.warn else MaterialTheme.colorScheme.primary,
        )
        Column(verticalArrangement = Arrangement.spacedBy(Space.xs)) {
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
