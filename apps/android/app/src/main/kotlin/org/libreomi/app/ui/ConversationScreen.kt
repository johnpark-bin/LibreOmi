package org.libreomi.app.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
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
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import org.libreomi.app.R
import uniffi.libreomi.Conversation
import uniffi.libreomi.CorrectionSuggestion
import uniffi.libreomi.Job
import uniffi.libreomi.Source
import uniffi.libreomi.Topic

private data class ConversationDetail(
    val conversation: Conversation?,
    val jobs: List<Job>,
    val suggestions: List<CorrectionSuggestion>,
)

/** 상세. 요약이 끝나거나 전사가 합쳐지면 열어 둔 채로 바뀐다. */
@Composable
fun ConversationScreen(id: String) {
    val ui = LocalUi.current
    val model = rememberLoad("conversation") {
        ui.data.watch(Topic.CONVERSATIONS, Topic.JOBS) {
            // 작업을 먼저 읽는다. 거꾸로 하면 그사이 끝난 요약이 없는 것처럼 보일 수 있다.
            val jobs = jobs()
            val conv = conversation(id)
            val suggestions = if (conv != null) correctionSuggestions(id) else emptyList()
            ConversationDetail(conv, jobs.filter { it.target == id }, suggestions)
        }
    }
    val conversation = model.valueOrNull()?.conversation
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
            LoadContent(model) { detail ->
                if (detail.conversation == null) {
                    Placeholder(
                        R.drawable.ic_search_x,
                        stringResource(R.string.conversation_missing),
                        stringResource(R.string.conversation_missing_hint),
                    )
                } else {
                    Details(detail.conversation, detail.jobs, detail.suggestions)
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
private fun Details(
    conversation: Conversation,
    jobs: List<Job>,
    suggestions: List<CorrectionSuggestion>,
) {
    val ui = LocalUi.current
    val settings by ui.data.settings.collectAsStateWithLifecycle()
    val resources = LocalResources.current
    val clock = Clock(resources)
    val durationMs = conversationDurationMs(conversation)
    var remembering by rememberSaveable { mutableStateOf<String?>(null) }
    var addingRuleFrom by rememberSaveable { mutableStateOf<String?>(null) }
    var showRawIndices by rememberSaveable(conversation.id) { mutableStateOf(IntArray(0)) }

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
        if (suggestions.isNotEmpty()) {
            item("corrections") { CorrectionSuggestionsCard(conversation.id, suggestions) }
        }
        item { Heading(R.string.conversation_transcript) }
        if (conversation.segments.isEmpty()) item { Hint(stringResource(R.string.conversation_no_transcript)) }
        items(conversation.segments.size) { index ->
            val segment = conversation.segments[index]
            val timestamp = segmentTimestampMs(conversation.createdAt, segment)?.let(clock::timeWithSeconds)
            val rawText = segment.rawText
            val showRaw = rawText != null && index in showRawIndices
            SelectionContainer {
                SegmentRow(
                    segment,
                    timestamp = timestamp,
                    displayText = if (showRaw) rawText else segment.text,
                    below = {
                        if (showRaw) {
                            Hint(
                                stringResource(R.string.conversation_showing_raw),
                                Modifier.padding(top = Space.hair),
                            )
                        }
                        FlowRow(
                            Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(Space.xs),
                            itemVerticalAlignment = Alignment.CenterVertically,
                        ) {
                            if (rawText != null) {
                                TextAction(
                                    if (showRaw) R.string.conversation_show_corrected else R.string.conversation_show_raw,
                                ) {
                                    showRawIndices = if (showRaw) {
                                        showRawIndices.filterNot { it == index }.toIntArray()
                                    } else {
                                        showRawIndices + index
                                    }
                                }
                            }
                            IconAction(R.drawable.ic_pencil, R.string.replacements_add_from_segment) {
                                addingRuleFrom = rawText ?: segment.text
                            }
                            IconAction(R.drawable.ic_bookmark_plus, R.string.conversation_remember) {
                                remembering = segment.text
                            }
                        }
                    },
                )
            }
        }
    }
    remembering?.let { text ->
        MemoryDialog(R.string.conversation_remember, text, { remembering = null }) { content ->
            saveMemory(null, content, conversation.id)
        }
    }
    addingRuleFrom?.let { initial ->
        ReplacementRuleDialog(
            title = R.string.replacements_add,
            rules = settings.replacements,
            initialFrom = initial,
            onDismiss = { addingRuleFrom = null },
            onSave = { from, to, ignoreCase ->
                ui.act.run {
                    ui.data.updateSettings { copy(replacements = addReplacementRule(replacements, from, to, ignoreCase)) }
                    val updated = ui.data.io { applyReplacementsToConversation(conversation.id) }
                    ui.act.show(
                        if (updated > 0u) {
                            text(R.string.replacements_saved_updated, updated.toInt())
                        } else {
                            text(R.string.replacements_saved_none)
                        },
                    )
                }
            },
        )
    }
}

@Composable
private fun CorrectionSuggestionsCard(
    conversationId: String,
    suggestions: List<CorrectionSuggestion>,
) {
    val ui = LocalUi.current
    AppCard(Modifier.padding(top = Space.s)) {
        Column(Modifier.padding(Space.l), Arrangement.spacedBy(Space.s)) {
            Text(stringResource(R.string.corrections_title), style = MaterialTheme.typography.titleMedium)
            Hint(stringResource(R.string.corrections_hint))
            for (suggestion in suggestions) {
                Column(Modifier.fillMaxWidth()) {
                    Text(stringResource(R.string.replacements_pair, suggestion.from, suggestion.to))
                    FlowRow(
                        Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.End,
                        itemVerticalAlignment = Alignment.CenterVertically,
                    ) {
                        TextAction(R.string.corrections_dismiss) {
                            ui.act.run { ui.data.io { dismissCorrectionSuggestion(conversationId, suggestion.from) } }
                        }
                        TextAction(R.string.corrections_accept) {
                            ui.act.run {
                                val updated = ui.data.io {
                                    acceptCorrectionSuggestion(conversationId, suggestion.from, suggestion.to)
                                }
                                ui.data.refreshSettings()
                                ui.act.show(
                                    if (updated > 0u) {
                                        text(R.string.corrections_accepted_updated, updated.toInt())
                                    } else {
                                        text(R.string.corrections_accepted_none)
                                    },
                                )
                            }
                        }
                    }
                }
            }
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
