package org.libreomi.app.ui

import androidx.annotation.StringRes
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import org.libreomi.app.R
import uniffi.libreomi.ReplacementRule

const val MAX_REPLACEMENT_RULES = 500

enum class ReplacementDraftIssue { EMPTY_FROM, DUPLICATE_FROM, LIMIT_REACHED }

fun replacementKey(from: String): String = from.trim().lowercase()

fun validateReplacementDraft(
    rules: List<ReplacementRule>,
    from: String,
    editingIndex: Int? = null,
): ReplacementDraftIssue? {
    val trimmed = from.trim()
    if (trimmed.isEmpty()) return ReplacementDraftIssue.EMPTY_FROM
    val key = replacementKey(trimmed)
    val duplicate = rules.withIndex().any { (idx, rule) ->
        idx != editingIndex && replacementKey(rule.from) == key
    }
    if (duplicate) return ReplacementDraftIssue.DUPLICATE_FROM
    if (editingIndex == null && rules.size >= MAX_REPLACEMENT_RULES) {
        return ReplacementDraftIssue.LIMIT_REACHED
    }
    return null
}

fun addReplacementRule(
    rules: List<ReplacementRule>,
    from: String,
    to: String,
    ignoreCase: Boolean = true,
): List<ReplacementRule> {
    val trimmedFrom = from.trim()
    val trimmedTo = to.trim()
    if (trimmedFrom.isEmpty()) return rules
    val key = replacementKey(trimmedFrom)
    if (rules.any { replacementKey(it.from) == key }) return rules
    if (rules.size >= MAX_REPLACEMENT_RULES) return rules
    return rules + ReplacementRule(from = trimmedFrom, to = trimmedTo, ignoreCase = ignoreCase)
}

fun updateReplacementRule(
    rules: List<ReplacementRule>,
    index: Int,
    from: String,
    to: String,
    ignoreCase: Boolean,
): List<ReplacementRule> {
    if (index !in rules.indices) return rules
    val trimmedFrom = from.trim()
    val trimmedTo = to.trim()
    if (trimmedFrom.isEmpty()) return rules
    val key = replacementKey(trimmedFrom)
    if (rules.withIndex().any { (idx, rule) -> idx != index && replacementKey(rule.from) == key }) return rules
    return rules.toMutableList().apply {
        this[index] = ReplacementRule(from = trimmedFrom, to = trimmedTo, ignoreCase = ignoreCase)
    }
}

fun removeReplacementRule(rules: List<ReplacementRule>, index: Int): List<ReplacementRule> =
    if (index in rules.indices) rules.filterIndexed { i, _ -> i != index } else rules

/** 긴 표현 우선(코어 치환 우선순위와 동일) 정렬. 원래 인덱스를 유지해 편집·삭제 대상을 보존한다. */
fun sortedReplacementEntries(rules: List<ReplacementRule>): List<IndexedValue<ReplacementRule>> =
    rules.withIndex().sortedWith(
        compareByDescending<IndexedValue<ReplacementRule>> { it.value.from.length }
            .thenBy { replacementKey(it.value.from) },
    )

@Composable
fun ReplacementsScreen() {
    val ui = LocalUi.current
    val settings by ui.data.settings.collectAsStateWithLifecycle()
    val rules = settings.replacements
    val sorted = sortedReplacementEntries(rules)
    // null이면 닫힘, -1이면 새 규칙 추가, 0 이상이면 해당 인덱스의 규칙 편집.
    var editingIndex by rememberSaveable { mutableStateOf<Int?>(null) }
    var deletingIndex by rememberSaveable { mutableStateOf<Int?>(null) }

    Screen(
        stringResource(R.string.replacements_title),
        floating = { AddButton(R.string.replacements_add) { editingIndex = -1 } },
    ) { padding ->
        Column(Modifier.padding(padding).fillMaxSize()) {
            if (rules.isEmpty()) {
                AppCard(Modifier.padding(horizontal = Space.l, vertical = Space.s)) {
                    Hint(stringResource(R.string.replacements_guide), Modifier.padding(Space.l))
                }
                Column(Modifier.weight(1f)) {
                    Placeholder(
                        R.drawable.ic_languages,
                        stringResource(R.string.replacements_empty),
                        stringResource(R.string.replacements_empty_hint),
                    )
                }
            } else {
                LazyColumn(
                    Modifier.fillMaxSize(),
                    contentPadding = ListPadding,
                    verticalArrangement = Arrangement.spacedBy(Space.s),
                ) {
                    item("guide") {
                        AppCard {
                            Column(Modifier.padding(Space.l), Arrangement.spacedBy(Space.xs)) {
                                Hint(stringResource(R.string.replacements_guide))
                                Hint(
                                    stringResource(R.string.replacements_count_limit, rules.size, MAX_REPLACEMENT_RULES),
                                    color = MaterialTheme.colorScheme.onSurface,
                                )
                            }
                        }
                    }
                    items(sorted, key = { (_, rule) -> replacementKey(rule.from) }) { (index, rule) ->
                        val toDisplay = rule.to.ifEmpty { stringResource(R.string.replacements_to_deleted) }
                        AppCard(
                            Modifier.clickable(role = Role.Button) { editingIndex = index },
                        ) {
                            Column(Modifier.padding(start = Space.l, end = Space.xs, top = Space.m, bottom = Space.xs)) {
                                Text(
                                    stringResource(R.string.replacements_pair, rule.from, toDisplay),
                                    Modifier.padding(end = Space.m),
                                    style = MaterialTheme.typography.titleMedium,
                                )
                                FlowRow(
                                    Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                    itemVerticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Hint(
                                        stringResource(
                                            if (rule.ignoreCase) {
                                                R.string.replacements_badge_ignore_case
                                            } else {
                                                R.string.replacements_badge_match_case
                                            },
                                        ),
                                        Modifier.padding(end = Space.s),
                                    )
                                    Row(verticalAlignment = Alignment.CenterVertically) {
                                        IconAction(R.drawable.ic_pencil, R.string.common_edit) { editingIndex = index }
                                        IconAction(R.drawable.ic_trash, R.string.common_delete) { deletingIndex = index }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    editingIndex?.let { idx ->
        val isNew = idx < 0
        val current = if (isNew) null else rules.getOrNull(idx)
        if (isNew || current != null) {
            ReplacementRuleDialog(
                title = if (isNew) R.string.replacements_add else R.string.replacements_edit,
                rules = rules,
                initialFrom = current?.from.orEmpty(),
                initialTo = current?.to.orEmpty(),
                initialIgnoreCase = current?.ignoreCase ?: true,
                editingIndex = if (isNew) null else idx,
                onDismiss = { editingIndex = null },
                onSave = { from, to, ignoreCase ->
                    ui.act.run(R.string.common_saved) {
                        ui.data.updateSettings {
                            copy(
                                replacements = if (isNew) {
                                    addReplacementRule(replacements, from, to, ignoreCase)
                                } else {
                                    updateReplacementRule(replacements, idx, from, to, ignoreCase)
                                },
                            )
                        }
                    }
                },
            )
        }
    }

    deletingIndex?.let { idx ->
        val target = rules.getOrNull(idx)
        if (target != null) {
            val toDisplay = target.to.ifEmpty { stringResource(R.string.replacements_to_deleted) }
            ConfirmDialog(
                stringResource(R.string.replacements_delete_title),
                stringResource(R.string.replacements_pair, target.from, toDisplay),
                R.string.common_delete,
                onDismiss = { deletingIndex = null },
            ) {
                ui.act.run(R.string.common_deleted) {
                    ui.data.updateSettings { copy(replacements = removeReplacementRule(replacements, idx)) }
                }
            }
        }
    }
}

@Composable
fun ReplacementRuleDialog(
    @StringRes title: Int,
    rules: List<ReplacementRule>,
    initialFrom: String,
    initialTo: String = "",
    initialIgnoreCase: Boolean = true,
    editingIndex: Int? = null,
    onDismiss: () -> Unit,
    onSave: (from: String, to: String, ignoreCase: Boolean) -> Unit,
) {
    var from by rememberSaveable(title, editingIndex, initialFrom) { mutableStateOf(initialFrom) }
    var to by rememberSaveable(title, editingIndex, initialTo) { mutableStateOf(initialTo) }
    var ignoreCase by rememberSaveable(title, editingIndex, initialIgnoreCase) { mutableStateOf(initialIgnoreCase) }
    var fromTouched by rememberSaveable(title, editingIndex) { mutableStateOf(initialFrom.isNotEmpty()) }

    val issue = validateReplacementDraft(rules, from, editingIndex)
    val showError = issue != null && (fromTouched || issue != ReplacementDraftIssue.EMPTY_FROM)
    val fromSupport = when {
        showError && issue == ReplacementDraftIssue.EMPTY_FROM -> R.string.replacements_error_empty
        showError && issue == ReplacementDraftIssue.DUPLICATE_FROM -> R.string.replacements_error_duplicate
        showError && issue == ReplacementDraftIssue.LIMIT_REACHED -> R.string.replacements_error_limit
        else -> null
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(title)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(Space.m)) {
                OutlinedTextField(
                    from,
                    {
                        fromTouched = true
                        from = it
                    },
                    Modifier.fillMaxWidth(),
                    label = { Text(stringResource(R.string.replacements_from)) },
                    supportingText = fromSupport?.let { { Text(stringResource(it)) } },
                    isError = showError,
                    minLines = 1,
                    maxLines = 3,
                )
                OutlinedTextField(
                    to,
                    { to = it },
                    Modifier.fillMaxWidth(),
                    label = { Text(stringResource(R.string.replacements_to)) },
                    supportingText = { Text(stringResource(R.string.replacements_to_hint)) },
                    minLines = 1,
                    maxLines = 3,
                )
                Row(
                    Modifier.fillMaxWidth()
                        .heightIn(min = Sizes.touch)
                        .toggleable(ignoreCase, role = Role.Switch, onValueChange = { ignoreCase = it }),
                    horizontalArrangement = Arrangement.spacedBy(Space.m),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(stringResource(R.string.replacements_ignore_case), Modifier.weight(1f))
                    Switch(ignoreCase, onCheckedChange = null)
                }
            }
        },
        dismissButton = { TextAction(R.string.common_cancel, onClick = onDismiss) },
        confirmButton = {
            TextAction(R.string.common_save, enabled = issue == null) {
                onDismiss()
                onSave(from.trim(), to.trim(), ignoreCase)
            }
        },
    )
}
