package org.libreomi.app.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Chat
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.DeleteSweep
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import org.libreomi.app.AppData
import org.libreomi.app.R
import uniffi.libreomi.ChatMessage
import uniffi.libreomi.Event
import uniffi.libreomi.Failure
import uniffi.libreomi.FailureKind
import uniffi.libreomi.Topic

/** 답을 기다리는 중인지와 마지막 실패. 기기 버튼으로 한 질문도 같은 사건으로 온다. */
class ChatModel(private val data: AppData) : ViewModel() {
    val thinking = MutableStateFlow(false)
    val failure = MutableStateFlow<Failure?>(null)

    init {
        viewModelScope.launch {
            data.events.collect { event ->
                when (event) {
                    is Event.Thinking -> begin()
                    is Event.Answer -> thinking.value = false
                    is Event.AnswerFailed -> {
                        thinking.value = false
                        failure.value = event.failure
                    }
                    else -> Unit
                }
            }
        }
    }

    private fun begin() {
        thinking.value = true
        failure.value = null
    }

    suspend fun send(question: String) {
        begin()
        var sent = false
        try {
            data.io { ask(question) }
            sent = true
        } finally {
            if (!sent) thinking.value = false
        }
    }

    /** 답을 못 받은 마지막 질문을 다시 한다. 같은 질문이 두 번 남지 않게 앞의 것을 지운다. */
    suspend fun retry() {
        val last = data.io { chat(1u) }.lastOrNull()?.takeIf { it.isUser }
        if (last == null) {
            failure.value = null
            return
        }
        send(last.text)
        data.io { deleteChatMessage(last.id) }
    }

    suspend fun deleteAll() {
        failure.value = null
        data.io { clearChat() }
    }
}

// ponytail: 최근 500건만 보인다. 더 오래된 대화를 찾을 일이 생기면 쪽을 나눈다.
private const val SHOWN = 500u

@Composable
fun ChatScreen(model: ChatModel) {
    val ui = LocalUi.current
    val messages = rememberLoad("chat") { ui.data.watch(Topic.CHAT) { chat(SHOWN) } }
    val thinking by model.thinking.collectAsStateWithLifecycle()
    val failure by model.failure.collectAsStateWithLifecycle()
    var draft by rememberSaveable { mutableStateOf("") }
    var clearing by rememberSaveable { mutableStateOf(false) }

    Screen(
        stringResource(R.string.chat_title),
        actions = {
            IconAction(Icons.Default.DeleteSweep, R.string.chat_clear, !messages.valueOrNull().isNullOrEmpty()) {
                clearing = true
            }
        },
        bottom = {
            Row(
                Modifier.padding(start = 16.dp, end = 8.dp, top = 8.dp, bottom = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                OutlinedTextField(
                    draft,
                    { draft = it },
                    Modifier.weight(1f),
                    label = { Text(stringResource(R.string.chat_input)) },
                    maxLines = 4,
                )
                IconAction(Icons.AutoMirrored.Filled.Send, R.string.chat_send, draft.isNotBlank() && !thinking) {
                    val question = draft.trim()
                    draft = ""
                    ui.act.run { model.send(question) }
                }
            }
        },
    ) { padding ->
        Column(Modifier.padding(padding).fillMaxSize()) {
            Hint(stringResource(R.string.chat_context), Modifier.padding(horizontal = 16.dp, vertical = 4.dp))
            Box(Modifier.weight(1f)) {
                LoadContent(messages) { all ->
                    if (all.isEmpty() && !thinking) {
                        Placeholder(
                            Icons.AutoMirrored.Filled.Chat,
                            stringResource(R.string.chat_empty),
                            stringResource(R.string.chat_empty_hint),
                        )
                    } else {
                        Bubbles(all, thinking, failure) { ui.act.run { model.retry() } }
                    }
                }
            }
        }
    }
    if (clearing) {
        ConfirmDialog(
            stringResource(R.string.chat_clear_title),
            stringResource(R.string.chat_clear_body),
            R.string.common_delete,
            onDismiss = { clearing = false },
        ) { ui.act.run { model.deleteAll() } }
    }
}

@Composable
private fun Bubbles(messages: List<ChatMessage>, thinking: Boolean, failure: Failure?, onRetry: () -> Unit) {
    val ui = LocalUi.current
    val state = rememberLazyListState()
    val count = messages.size + (if (thinking) 1 else 0) + (if (failure != null) 1 else 0)
    LaunchedEffect(count) { if (count > 0) state.animateScrollToItem(count - 1) }
    LazyColumn(
        Modifier.fillMaxSize(),
        state,
        PaddingValues(16.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        items(messages, key = { it.id }) { Bubble(it) }
        if (thinking) {
            item("thinking") {
                Row(
                    Modifier.semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite },
                    Arrangement.spacedBy(12.dp),
                    Alignment.CenterVertically,
                ) {
                    CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
                    Hint(stringResource(R.string.chat_thinking))
                }
            }
        }
        if (failure != null) {
            item("failure") {
                val problem = failure.problem()
                NoticeCard(Icons.Default.Warning, stringResource(problem.text), detail = problem.detail) {
                    if (failure.kind == FailureKind.NOT_CONFIGURED || failure.kind == FailureKind.PERMANENT) {
                        TextAction(R.string.processing_open) { ui.go(Routes.PROCESSING) }
                    }
                    TextAction(R.string.common_retry, onClick = onRetry)
                }
            }
        }
    }
}

@Composable
private fun Bubble(message: ChatMessage) {
    val scheme = MaterialTheme.colorScheme
    val who = stringResource(if (message.isUser) R.string.chat_me else R.string.chat_ai)
    Box(Modifier.fillMaxWidth(), if (message.isUser) Alignment.CenterEnd else Alignment.CenterStart) {
        SelectionContainer {
            Text(
                message.text,
                Modifier.widthIn(max = 320.dp)
                    .background(if (message.isUser) scheme.primaryContainer else scheme.surfaceContainerHigh, MaterialTheme.shapes.medium)
                    .padding(horizontal = 16.dp, vertical = 10.dp)
                    .semantics { contentDescription = "$who: ${message.text}" },
                color = if (message.isUser) scheme.onPrimaryContainer else scheme.onSurface,
            )
        }
    }
}
