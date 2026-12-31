package org.libreomi.app.ui

import android.content.res.Resources
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import org.libreomi.app.R
import uniffi.libreomi.ActiveJob
import uniffi.libreomi.Job
import uniffi.libreomi.QueueProgress
import uniffi.libreomi.Source
import uniffi.libreomi.Topic
import uniffi.libreomi.WaitingRecording

@Composable
fun rememberJobs(): LoadModel<List<Job>> {
    val data = LocalUi.current.data
    return rememberLoad("jobs") { data.watch(Topic.JOBS) { jobs() } }
}

@Composable
fun rememberQueueProgress(): LoadModel<QueueProgress> {
    val data = LocalUi.current.data
    return rememberLoad("queue_progress") { data.watch(Topic.JOBS) { queueProgress() } }
}

@StringRes
fun Job.label(): Int = when (kind) {
    "transcribe" -> R.string.queue_transcribe
    "summarize" -> R.string.queue_summarize
    else -> R.string.queue_note
}

/** 보류(미실행) → 처리 중 → 대기 중(다음 시도 시각 순). */
fun queueOrder(jobs: List<Job>, activeIds: Set<String> = emptySet()): List<Job> = jobs.sortedWith(
    compareBy(
        { !(it.held && it.id !in activeIds) },
        { it.id !in activeIds },
        { it.nextAttemptAt },
    ),
)

/** 말을 찾지 못해 멈춘 녹음. 한꺼번에 지울 수 있다. */
fun silentRecordings(jobs: List<Job>): List<String> =
    jobs.filter { it.held && it.problem()?.text == R.string.queue_no_speech }.map { it.target }

fun QueueProgress.batchTotal(): Int = (completed + active + queued).toInt()

fun QueueProgress.hasActiveBatch(): Boolean = active > 0u || queued > 0u

/** 완료 건이나 실행 중 세부 진행률이 있을 때만 결정적 진행률을 돌려준다. */
fun QueueProgress.determinateProgress(): Float? {
    if (!hasActiveBatch()) return null
    val hasSignal = completed > 0u || activeJobs.any { it.progress != null }
    return if (hasSignal) progress?.coerceIn(0f, 1f) else null
}

/** 100%가 되기 전에는 올림하지 않는다. */
fun queueProgressPercent(progress: Float): Int = (progress.coerceIn(0f, 1f) * 100f).toInt()

/** 0보다 큰 남은 시간이 0초로 보이지 않도록 1초로 올린다. */
fun queueEtaDisplayMs(etaMs: Long): Long = if (etaMs > 0L) etaMs.coerceAtLeast(1_000L) else etaMs

/** 설정 화면의 처리 대기열 줄에 보이는 짧은 진행률·ETA 요약. */
fun queueSummaryText(resources: Resources, progress: QueueProgress): String {
    if (!progress.hasActiveBatch()) {
        return if (progress.held > 0u) {
            resources.getString(R.string.queue_held_count, progress.held.toInt())
        } else {
            resources.getString(R.string.queue_empty)
        }
    }
    val done = progress.completed.toInt()
    val total = progress.batchTotal()
    val determinate = progress.determinateProgress()
    val main = when {
        determinate != null -> resources.getString(R.string.queue_summary_progress, queueProgressPercent(determinate), done, total)
        progress.active > 0u -> resources.getString(R.string.queue_summary_count, done, total)
        else -> resources.getString(R.string.queue_summary_waiting, done, total)
    }
    val eta = progress.etaMs?.let { resources.getString(R.string.sd_time_left, resources.duration(queueEtaDisplayMs(it))) }
    val held = progress.held.takeIf { it > 0u }?.let { resources.getString(R.string.queue_held_badge, it.toInt()) }
    return listOfNotNull(main, eta, held).joinToString(" · ")
}

private class Queue(
    val jobs: List<Job>,
    val progress: QueueProgress,
    val titles: Map<String, String>,
    val recordings: Map<String, WaitingRecording>,
)

@Composable
fun QueueScreen() {
    val ui = LocalUi.current
    var deleting by rememberSaveable { mutableStateOf<String?>(null) }
    // 확인 창을 연 때의 목록만 지운다. 그 사이에 멈춘 녹음은 남는다.
    var deletingSilent by rememberSaveable { mutableStateOf(emptyList<String>()) }
    val model = rememberLoad("queue") {
        ui.data.watch(Topic.JOBS, Topic.CONVERSATIONS) {
            val progress = queueProgress()
            val activeIds = progress.activeJobs.mapTo(mutableSetOf()) { it.id }
            Queue(
                queueOrder(jobs(), activeIds),
                progress,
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
                    val activeById = queue.progress.activeJobs.associateBy { it.id }
                    LazyColumn(
                        Modifier.fillMaxSize(),
                        contentPadding = PaddingValues(Space.l),
                        verticalArrangement = Arrangement.spacedBy(Space.s),
                    ) {
                        if (queue.progress.hasActiveBatch()) {
                            item(key = "progress_summary") { QueueSummaryCard(queue.progress) }
                        }
                        item(key = "header_actions") {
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
                            JobCard(job, queue.titles[job.target], queue.recordings[job.target], activeById[job.id]) {
                                deleting = job.target
                            }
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
private fun QueueSummaryCard(progress: QueueProgress) = AppCard {
    val resources = LocalResources.current
    val done = progress.completed.toInt()
    val total = progress.batchTotal()
    val determinate = progress.determinateProgress()
    Column(Modifier.padding(Space.l), verticalArrangement = Arrangement.spacedBy(Space.s)) {
        FlowRow(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(Space.s),
            verticalArrangement = Arrangement.spacedBy(Space.xs),
            itemVerticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                if (determinate != null) {
                    stringResource(R.string.queue_progress_with_percent, queueProgressPercent(determinate), done, total)
                } else {
                    stringResource(R.string.queue_progress_ratio, done, total)
                },
                Modifier.semantics { liveRegion = LiveRegionMode.Polite },
                style = MaterialTheme.typography.titleMedium,
            )
            if (progress.held > 0u) {
                HeldBadge(progress.held.toInt())
            }
        }
        if (determinate != null) {
            LinearProgressIndicator(progress = { determinate }, modifier = Modifier.fillMaxWidth())
        } else {
            LinearProgressIndicator(modifier = Modifier.fillMaxWidth())
        }
        Hint(
            progress.etaMs?.let {
                stringResource(R.string.sd_time_left, resources.duration(queueEtaDisplayMs(it)))
            } ?: stringResource(R.string.queue_eta_calculating),
        )
        Hint(
            stringResource(
                R.string.queue_stage_counts,
                (progress.transcribe.active + progress.transcribe.queued).toInt(),
                (progress.summarize.active + progress.summarize.queued).toInt(),
                (progress.note.active + progress.note.queued).toInt(),
            ),
        )
    }
}

@Composable
private fun HeldBadge(count: Int) = Surface(
    color = MaterialTheme.colorScheme.warnContainer,
    contentColor = MaterialTheme.colorScheme.onWarnContainer,
    shape = MaterialTheme.shapes.small,
) {
    Row(
        Modifier.padding(horizontal = Space.s, vertical = Space.xs),
        horizontalArrangement = Arrangement.spacedBy(Space.xs),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        AppIcon(R.drawable.ic_triangle_exclamation_point, null, Modifier.size(Sizes.iconSmall), MaterialTheme.colorScheme.onWarnContainer)
        Text(stringResource(R.string.queue_held_badge, count), style = MaterialTheme.typography.labelMedium)
    }
}

@Composable
private fun JobCard(
    job: Job,
    title: String?,
    recording: WaitingRecording?,
    active: ActiveJob?,
    onDelete: () -> Unit,
) = AppCard {
    val resources = LocalResources.current
    val problem = job.problem()
    val isHeld = job.held && active == null
    Row(Modifier.padding(Space.l), Arrangement.spacedBy(Space.m)) {
        AppIcon(
            if (isHeld) R.drawable.ic_triangle_exclamation_point else R.drawable.ic_hourglass,
            null,
            tint = if (isHeld) MaterialTheme.colorScheme.warn else MaterialTheme.colorScheme.primary,
        )
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(Space.xs)) {
            Text(stringResource(job.label()), style = MaterialTheme.typography.titleMedium)
            if (recording != null) {
                val at = Clock(resources).full(recording.startedAt)
                val shown = if (recording.source == Source.SDCARD) stringResource(R.string.date_estimated, at) else at
                val duration = recording.durationMs?.let { " · ${resources.duration(it)}" }.orEmpty()
                Hint("$shown · ${stringResource(recording.source.label())}$duration")
            }
            if (title != null) Hint(title.ifBlank { stringResource(R.string.untitled) })
            if (active != null) {
                val jobProgress = active.progress?.coerceIn(0f, 1f)
                Hint(
                    if (jobProgress != null) {
                        stringResource(R.string.queue_processing_percent, queueProgressPercent(jobProgress))
                    } else {
                        stringResource(R.string.queue_processing)
                    },
                    color = MaterialTheme.colorScheme.primary,
                )
                if (jobProgress != null) {
                    LinearProgressIndicator(progress = { jobProgress }, modifier = Modifier.fillMaxWidth())
                } else {
                    LinearProgressIndicator(modifier = Modifier.fillMaxWidth())
                }
            }
            if (problem != null) {
                Text(stringResource(problem.text))
                problem.detail?.let { Hint(it) }
            }
            if (active == null) {
                Hint(
                    when {
                        job.held -> stringResource(R.string.queue_held)
                        job.attempts > 0u -> stringResource(
                            R.string.queue_next,
                            Clock(resources).due(job.nextAttemptAt),
                            job.attempts.toInt(),
                        )
                        else -> stringResource(R.string.queue_waiting)
                    },
                )
            }
        }
    }
    if (recording != null) Actions { TextAction(R.string.queue_delete, danger = true, onClick = onDelete) }
}
