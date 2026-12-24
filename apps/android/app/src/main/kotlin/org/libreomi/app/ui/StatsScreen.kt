package org.libreomi.app.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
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
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.KeyboardType
import java.text.NumberFormat
import java.time.Duration
import java.util.Locale
import kotlinx.coroutines.flow.combine
import org.libreomi.app.R
import uniffi.libreomi.Conversation
import uniffi.libreomi.Core
import uniffi.libreomi.LlmPrice
import uniffi.libreomi.Memory
import uniffi.libreomi.Settings
import uniffi.libreomi.Task
import uniffi.libreomi.Topic
import uniffi.libreomi.UsageReport

data class Totals(
    val conversations: Int,
    val thisWeek: Int,
    val recordedMs: Long,
    val words: Long,
    val first: Long?,
    val memories: Int,
    val manualMemories: Int,
    val tasks: Int,
    val completedTasks: Int,
)

fun totals(conversations: Sequence<Conversation>, memories: List<Memory>, tasks: List<Task>, now: Long): Totals {
    val weekAgo = now - Duration.ofDays(7).toMillis()
    var count = 0
    var week = 0
    var recorded = 0.0
    var words = 0L
    var first: Long? = null
    for (c in conversations) {
        count++
        if (c.createdAt > weekAgo) week++
        recorded += c.segments.maxOfOrNull { it.end } ?: 0.0
        words += c.segments.sumOf { segment -> segment.text.split(Regex("\\s+")).count { it.isNotEmpty() } }
        first = minOf(first ?: c.createdAt, c.createdAt)
    }
    return Totals(
        count, week, (recorded * 1000).toLong(), words, first,
        memories.size, memories.count { it.category == "manual" },
        tasks.size, tasks.count { it.isCompleted },
    )
}

// ponytail: 단어를 세려고 전사문을 모두 읽는다. 대화가 수천 건이 되어 느려지면 코어에서 센다.
private fun Core.readTotals(): Totals {
    val ids = conversations("", UInt.MAX_VALUE, 0u).map { it.id }
    return totals(ids.asSequence().mapNotNull(::conversation), memories(), tasks(), System.currentTimeMillis())
}

@Composable
fun StatsScreen() {
    val ui = LocalUi.current
    val totals = rememberLoad("totals") {
        ui.data.watch(Topic.CONVERSATIONS, Topic.MEMORIES, Topic.TASKS) { readTotals() }
    }
    val usage = rememberLoad("usage") {
        // 단가를 바꾸면 비용도 바뀐다.
        combine(ui.data.settings, ui.data.watch(Topic.JOBS, Topic.CHAT, Topic.SESSION) { }) { settings, _ ->
            settings to ui.data.io { usage() }
        }
    }
    var resetting by rememberSaveable { mutableStateOf(false) }

    Screen(stringResource(R.string.stats_title)) { padding ->
        Column(Modifier.padding(padding)) {
            LoadContent(totals) { all ->
                Column(
                    Modifier.imePadding().fillMaxSize().verticalScroll(rememberScrollState()).padding(Space.l),
                    verticalArrangement = Arrangement.spacedBy(Space.m),
                ) {
                    TotalsCards(all)
                    usage.valueOrNull()?.let { (settings, report) -> UsageCards(settings, report) { resetting = true } }
                }
            }
        }
    }
    if (resetting) {
        ConfirmDialog(
            stringResource(R.string.stats_reset_title),
            stringResource(R.string.stats_reset_body),
            R.string.stats_reset,
            onDismiss = { resetting = false },
        ) {
            ui.act.run(R.string.stats_reset_done) {
                ui.data.io { resetUsage() }
                usage.retry()
            }
        }
    }
}

@Composable
private fun TotalsCards(all: Totals) {
    val resources = LocalResources.current
    val number = NumberFormat.getIntegerInstance(resources.shownLocale)
    Section(R.string.stats_totals) {
        Fact(R.string.stats_conversations, number.format(all.conversations))
        Fact(R.string.stats_week, number.format(all.thisWeek))
        Fact(R.string.stats_recorded, resources.duration(all.recordedMs))
        Fact(R.string.stats_words, number.format(all.words))
        Fact(R.string.stats_first, all.first?.let { Clock(resources).full(it) } ?: stringResource(R.string.stats_none))
        Fact(R.string.tab_tasks, stringResource(R.string.stats_tasks_done, all.completedTasks, all.tasks))
    }
    Section(R.string.tab_memories) {
        Fact(R.string.stats_auto, number.format(all.memories - all.manualMemories))
        Fact(R.string.stats_manual, number.format(all.manualMemories))
    }
}

@Composable
private fun UsageCards(settings: Settings, report: UsageReport, onReset: () -> Unit) {
    val ui = LocalUi.current
    val number = NumberFormat.getIntegerInstance(LocalResources.current.shownLocale)
    var pricing by rememberSaveable { mutableStateOf<String?>(null) }
    val empty = report.stt.isEmpty() && report.llm.isEmpty()
    Section(R.string.stats_usage) {
        Fact(R.string.stats_cost, money(report.cost))
        if (empty) Hint(stringResource(R.string.stats_no_usage), Modifier.padding(Space.l))
        for (stt in report.stt) {
            Line(stt.model, stringResource(R.string.stats_minutes, String.format(Locale.ROOT, "%.1f", stt.seconds / 60)))
        }
        for (llm in report.llm) {
            Line(
                llm.model,
                stringResource(R.string.stats_tokens, number.format(llm.inputTokens.toLong()), number.format(llm.outputTokens.toLong())),
            )
        }
        Hint(
            stringResource(if (report.cost == null) R.string.stats_cost_unknown else R.string.stats_cost_hint),
            Modifier.padding(horizontal = Space.l, vertical = Space.s),
        )
        if (!empty) Row(Modifier.padding(horizontal = Space.xs)) { TextAction(R.string.stats_reset, danger = true, onClick = onReset) }
    }
    Section(R.string.stats_prices) {
        Hint(stringResource(R.string.stats_prices_hint), Modifier.padding(Space.l))
        for (model in (report.llm.map { it.model } + settings.llmPrices.keys).distinct().sorted()) {
            val price = settings.llmPrices[model]
            Line(
                model,
                price?.let { stringResource(R.string.stats_price, money(it.input), money(it.output)) }
                    ?: stringResource(R.string.stats_price_default),
                onClick = { pricing = model },
            )
        }
        Row(Modifier.padding(horizontal = Space.xs)) {
            TextAction(R.string.stats_price_add) { pricing = "" }
            if (settings.llmPrices.isNotEmpty()) {
                TextAction(R.string.stats_prices_reset) {
                    ui.act.run(R.string.common_saved) { ui.data.updateSettings { copy(llmPrices = emptyMap()) } }
                }
            }
        }
    }
    pricing?.let { PriceDialog(it, settings.llmPrices[it]) { pricing = null } }
}

/** 모르는 비용은 0이 아니라 줄표로 보인다. */
fun money(dollars: Double?): String = when {
    dollars == null -> "—"
    dollars > 0 && dollars < 0.01 -> "< $0.01"
    else -> String.format(Locale.ROOT, "$%.2f", dollars)
}

/** 글자가 커서 한 줄에 못 들어가면 값을 다음 줄로 내린다. */
@Composable
private fun Fact(label: Int, value: String) = FlowRow(
    Modifier.fillMaxWidth().padding(horizontal = Space.l, vertical = Space.m).semantics(mergeDescendants = true) {},
    horizontalArrangement = Arrangement.SpaceBetween,
    itemVerticalAlignment = Alignment.CenterVertically,
) {
    Hint(stringResource(label), Modifier.padding(end = Space.l))
    Text(value, style = MaterialTheme.typography.titleMedium)
}

@Composable
private fun PriceDialog(name: String, old: LlmPrice?, onDismiss: () -> Unit) {
    val ui = LocalUi.current
    var model by rememberSaveable { mutableStateOf(name) }
    var input by rememberSaveable { mutableStateOf(old?.input?.toString().orEmpty()) }
    var output by rememberSaveable { mutableStateOf(old?.output?.toString().orEmpty()) }
    val price = parsePrice(input)?.let { i -> parsePrice(output)?.let { o -> LlmPrice(i, o) } }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.stats_price_edit)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(Space.m)) {
                OutlinedTextField(
                    model,
                    { model = it },
                    readOnly = name.isNotEmpty(),
                    label = { Text(stringResource(R.string.field_model)) },
                    singleLine = true,
                )
                PriceField(R.string.stats_price_input, input) { input = it }
                PriceField(R.string.stats_price_output, output) { output = it }
                if (old != null) {
                    TextAction(R.string.common_delete, danger = true) {
                        onDismiss()
                        ui.act.run { ui.data.updateSettings { copy(llmPrices = llmPrices - name) } }
                    }
                }
            }
        },
        dismissButton = { TextAction(R.string.common_cancel, onClick = onDismiss) },
        confirmButton = {
            TextAction(R.string.common_save, enabled = price != null && model.isNotBlank()) {
                onDismiss()
                if (price != null) {
                    ui.act.run(R.string.common_saved) {
                        ui.data.updateSettings { copy(llmPrices = llmPrices + (model.trim() to price)) }
                    }
                }
            }
        },
    )
}

@Composable
private fun PriceField(label: Int, value: String, onChange: (String) -> Unit) = OutlinedTextField(
    value,
    onChange,
    label = { Text(stringResource(label)) },
    isError = value.isNotEmpty() && parsePrice(value) == null,
    singleLine = true,
    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
)
