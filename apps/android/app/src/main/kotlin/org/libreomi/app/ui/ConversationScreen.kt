package org.libreomi.app.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import org.libreomi.app.R
import uniffi.libreomi.Conversation
import uniffi.libreomi.Job
import uniffi.libreomi.Source
import uniffi.libreomi.Topic

/** 상세. 요약이 끝나거나 전사가 합쳐지면 열어 둔 채로 바뀐다. */
@Composable
fun ConversationScreen(id: String) {
    val ui = LocalUi.current
    val model = rememberLoad("conversation") {
        ui.data.watch(Topic.CONVERSATIONS, Topic.JOBS) {
            // 작업을 먼저 읽는다. 거꾸로 하면 그사이 끝난 요약이 없는 것처럼 보일 수 있다.
            val jobs = jobs()
            conversation(id) to jobs.filter { it.target == id }
        }
    }
    val conversation = model.valueOrNull()?.first
    var dialog by rememberSaveable { mutableStateOf<String?>(null) }
    var menu by rememberSaveable { mutableStateOf(false) }

    Screen(
        stringResource(R.string.conversation_title),
        actions = {
            if (conversation != null) {
                IconAction(R.drawable.ic_pencil, R.string.conversation_edit) { dialog = "edit" }
                IconAction(R.drawable.ic_ellipsis_vertical, R.string.common_more) { menu = true }
                DropdownMenu(menu, { menu = false }) {
                    DropdownMenuItem(
                        { Text(stringResource(R.string.conversation_reprocess)) },
                        {
                            menu = false
                            dialog = "reprocess"
                        },
                    )
                    DropdownMenuItem(
                        { Text(stringResource(R.string.common_delete), color = MaterialTheme.colorScheme.error) },
                        {
                            menu = false
                            dialog = "delete"
                        },
                    )
                }
            }
        },
    ) { padding ->
        Column(Modifier.padding(padding)) {
            LoadContent(model) { (value, jobs) ->
                if (value == null) {
                    Placeholder(
                        R.drawable.ic_search_x,
                        stringResource(R.string.conversation_missing),
                        stringResource(R.string.conversation_missing_hint),
                    )
                } else {
                    Details(value, jobs)
                }
            }
        }
    }
    if (conversation == null) return
    val close = { dialog = null }
    when (dialog) {
        "edit" -> EditDialog(conversation, close)
        "reprocess" -> ConfirmDialog(
            stringResource(R.string.conversation_reprocess),
            stringResource(R.string.conversation_reprocess_body),
            R.string.conversation_reprocess,
            danger = false,
            onDismiss = close,
        ) { ui.act.run(R.string.conversation_reprocess_started) { ui.data.io { reprocessConversation(id) } } }
        "delete" -> ConfirmDialog(
            stringResource(R.string.history_delete_title),
            stringResource(R.string.history_delete_one),
            R.string.common_delete,
            onDismiss = close,
        ) {
            ui.act.run(R.string.common_deleted) { ui.data.io { deleteConversation(id) } }
            ui.back()
        }
    }
}

@Composable
private fun Details(conversation: Conversation, jobs: List<Job>) {
    val resources = LocalResources.current
    val clock = Clock(resources)
    val durationMs = conversationDurationMs(conversation)
    var remembering by rememberSaveable { mutableStateOf<String?>(null) }
    LazyColumn(
        Modifier.fillMaxSize(),
        contentPadding = PaddingValues(Space.l),
        verticalArrangement = Arrangement.spacedBy(Space.s),
    ) {
        item {
            Column(verticalArrangement = Arrangement.spacedBy(Space.xs)) {
                Text(
                    conversation.title.ifBlank { stringResource(R.string.untitled) },
                    Modifier.semantics { heading() },
                    style = MaterialTheme.typography.headlineSmall,
                )
                val at = clock.fullRange(conversation.createdAt, durationMs)
                val estimated = conversation.source == Source.SDCARD
                Hint(if (estimated) stringResource(R.string.date_estimated, at) else at)
                if (estimated) Hint(stringResource(R.string.conversation_time_estimated))
                Hint(
                    listOfNotNull(
                        resources.duration(durationMs),
                        conversation.source?.let { stringResource(it.label()) },
                    ).joinToString(" · "),
                )
                val stt = conversation.sttBackend?.let { stringResource(R.string.conversation_stt, stringResource(it.label())) }
                val llm = conversation.llmBackend?.let { stringResource(R.string.conversation_llm, stringResource(it.label())) }
                Hint(listOfNotNull(stt, llm).joinToString(" · "))
            }
        }
        items(jobs.size) { JobNotice(jobs[it]) }
        if (conversation.fragment) item { FragmentNotice(conversation.id) }
        item { Heading(R.string.conversation_summary) }
        item {
            if (conversation.summary.isBlank()) {
                Hint(stringResource(R.string.conversation_no_summary))
            } else {
                SelectionContainer { Text(conversation.summary) }
            }
        }
        item { Heading(R.string.conversation_transcript) }
        if (conversation.segments.isEmpty()) item { Hint(stringResource(R.string.conversation_no_transcript)) }
        items(conversation.segments.size) { index ->
            val segment = conversation.segments[index]
            val timestamp = segmentTimestampMs(conversation.createdAt, segment)?.let(clock::timeWithSeconds)
            SelectionContainer {
                SegmentRow(segment, timestamp = timestamp) {
                    IconAction(R.drawable.ic_bookmark_plus, R.string.conversation_remember) { remembering = segment.text }
                }
            }
        }
    }
    remembering?.let { text ->
        MemoryDialog(R.string.conversation_remember, text, { remembering = null }) { content ->
            saveMemory(null, content, conversation.id)
        }
    }
}

@Composable
private fun FragmentNotice(id: String) {
    val ui = LocalUi.current
    NoticeCard(
        R.drawable.ic_info,
        stringResource(R.string.fragment_label),
        MaterialTheme.colorScheme.primary,
        stringResource(R.string.fragment_body),
    ) {
        TextAction(R.string.fragment_keep) { ui.act.run(R.string.common_saved) { ui.data.io { setFragment(id, false) } } }
    }
}

@Composable
private fun JobNotice(job: Job) {
    val ui = LocalUi.current
    val problem = job.problem()
    if (problem == null) {
        NoticeCard(R.drawable.ic_hourglass, stringResource(job.label()), MaterialTheme.colorScheme.primary)
    } else {
        NoticeCard(R.drawable.ic_triangle_exclamation_point, stringResource(problem.text), detail = problem.detail) {
            TextAction(R.string.common_retry) { ui.act.run { ui.data.io { retryJobs() } } }
        }
    }
}

@Composable
private fun EditDialog(conversation: Conversation, onDismiss: () -> Unit) {
    val ui = LocalUi.current
    var title by rememberSaveable { mutableStateOf(conversation.title) }
    var summary by rememberSaveable { mutableStateOf(conversation.summary) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.conversation_edit)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(Space.m)) {
                OutlinedTextField(title, { title = it }, label = { Text(stringResource(R.string.field_title)) })
                OutlinedTextField(
                    summary,
                    { summary = it },
                    label = { Text(stringResource(R.string.conversation_summary)) },
                    minLines = 3,
                )
            }
        },
        dismissButton = { TextAction(R.string.common_cancel, onClick = onDismiss) },
        confirmButton = {
            val changed = title.trim() != conversation.title || summary.trim() != conversation.summary
            TextAction(R.string.common_save, enabled = changed) {
                onDismiss()
                ui.act.run(R.string.common_saved) { ui.data.io { editConversation(conversation.id, title, summary) } }
            }
        },
    )
}
