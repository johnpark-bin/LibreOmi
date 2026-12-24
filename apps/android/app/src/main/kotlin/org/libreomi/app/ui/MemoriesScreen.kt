package org.libreomi.app.ui

import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Lightbulb
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.Icon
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
import androidx.compose.ui.unit.dp
import org.libreomi.app.R
import uniffi.libreomi.Core
import uniffi.libreomi.Topic

@Composable
fun MemoriesScreen() {
    val ui = LocalUi.current
    val model = rememberLoad("memories") { ui.data.watch(Topic.MEMORIES) { memories() } }
    // 고치거나 지울 메모리의 ID. 빈 값이면 새로 만든다.
    var editing by rememberSaveable { mutableStateOf<String?>(null) }
    var deleting by rememberSaveable { mutableStateOf<String?>(null) }
    val memories = model.valueOrNull().orEmpty()

    Screen(
        stringResource(R.string.tab_memories),
        canGoBack = false,
        floating = { AddButton(R.string.memories_add) { editing = "" } },
    ) { padding ->
        Column(Modifier.padding(padding)) {
            LoadContent(model) { all ->
                if (all.isEmpty()) {
                    Placeholder(
                        Icons.Default.Lightbulb,
                        stringResource(R.string.memories_empty),
                        stringResource(R.string.memories_empty_hint),
                    )
                } else {
                    val clock = Clock(LocalResources.current)
                    LazyColumn(
                        Modifier.fillMaxSize(),
                        contentPadding = ListPadding,
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        items(all, key = { it.id }) { memory ->
                            SwipeToDelete({ deleting = memory.id }) {
                                AppCard {
                                    Column(Modifier.padding(start = 16.dp, end = 4.dp, top = 16.dp)) {
                                        Text(memory.content, Modifier.padding(end = 12.dp))
                                        Row(verticalAlignment = Alignment.CenterVertically) {
                                            Hint(clock.past(memory.createdAt), Modifier.weight(1f))
                                            IconAction(Icons.Default.Edit, R.string.common_edit) { editing = memory.id }
                                            IconAction(Icons.Default.Delete, R.string.common_delete) { deleting = memory.id }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    editing?.let { id ->
        val old = memories.find { it.id == id }
        // 고치는 사이 지워졌으면 닫는다.
        if (id.isEmpty() || old != null) {
            val title = if (old == null) R.string.memories_add else R.string.memories_edit
            MemoryDialog(title, old?.content.orEmpty(), { editing = null }, old != null) { saveMemory(old?.id, it, null) }
        }
    }
    deleting?.let { id ->
        ConfirmDialog(
            stringResource(R.string.memories_delete_title),
            memories.find { it.id == id }?.content.orEmpty(),
            R.string.common_delete,
            onDismiss = { deleting = null },
        ) { ui.act.run(R.string.common_deleted) { ui.data.io { deleteMemory(id) } } }
    }
}

/** 떠 있는 버튼이 마지막 항목을 가리지 않게 아래를 비운다. */
val ListPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 96.dp)

@Composable
fun AddButton(@StringRes label: Int, onClick: () -> Unit) = FloatingActionButton(
    onClick,
    containerColor = MaterialTheme.colorScheme.primaryContainer,
    contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
) { Icon(Icons.Default.Add, stringResource(label)) }

/** `mustChange`면 처음과 같은 내용은 저장하지 않는다. */
@Composable
fun MemoryDialog(
    @StringRes title: Int,
    initial: String,
    onDismiss: () -> Unit,
    mustChange: Boolean = false,
    save: Core.(String) -> Unit,
) {
    val ui = LocalUi.current
    var content by rememberSaveable { mutableStateOf(initial) }
    val trimmed = content.trim()
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(title)) },
        text = {
            OutlinedTextField(
                content,
                { content = it },
                label = { Text(stringResource(R.string.memories_field)) },
                minLines = 2,
                maxLines = 8,
            )
        },
        dismissButton = { TextAction(R.string.common_cancel, onClick = onDismiss) },
        confirmButton = {
            TextAction(R.string.common_save, enabled = trimmed.isNotEmpty() && !(mustChange && trimmed == initial)) {
                onDismiss()
                ui.act.run(R.string.memories_saved) { ui.data.io { save(trimmed) } }
            }
        },
    )
}
