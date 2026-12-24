package org.libreomi.app.ui

import android.net.ConnectivityManager
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Download
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import org.libreomi.app.R
import org.libreomi.app.inference.ModelInfo
import org.libreomi.app.inference.ModelKind
import org.libreomi.app.inference.ModelState

@Composable
fun ModelsScreen() {
    val manager = LocalUi.current.services.models
    val states by manager.states.collectAsStateWithLifecycle()
    var deleting by rememberSaveable { mutableStateOf<String?>(null) }
    var downloading by rememberSaveable { mutableStateOf<String?>(null) }
    val orphans by manager.orphans.collectAsStateWithLifecycle()
    if (manager.models.isEmpty() && orphans.isEmpty()) {
        Screen(stringResource(R.string.models_title)) { padding ->
            Column(Modifier.padding(padding)) {
                Placeholder(
                    Icons.Default.Download,
                    stringResource(R.string.models_none),
                    stringResource(R.string.models_none_hint),
                )
            }
        }
        return
    }
    CardScreen(stringResource(R.string.models_title)) {
        Hint(stringResource(R.string.models_about))
        for ((kind, title) in listOf(ModelKind.STT to R.string.models_stt, ModelKind.LLM to R.string.models_llm)) {
            val models = manager.models.filter { it.kind == kind }
            if (models.isEmpty()) continue
            Heading(title)
            for (model in models) {
                ModelCard(model, states[model.id] ?: ModelState.Missing, { downloading = model.id }) { deleting = model.id }
            }
        }
        if (orphans.isNotEmpty()) {
            Heading(R.string.models_orphans)
            Hint(stringResource(R.string.models_orphans_hint))
            for ((id, bytes) in orphans) {
                AppCard {
                    Line(id, LocalResources.current.megabytes(bytes)) {
                        TextAction(R.string.common_delete, danger = true) { deleting = id }
                    }
                }
            }
        }
    }
    manager.models.find { it.id == downloading }?.let { model ->
        val context = LocalContext.current
        val metered = remember(model.id) {
            context.getSystemService(ConnectivityManager::class.java).isActiveNetworkMetered
        }
        ConfirmDialog(
            stringResource(R.string.models_confirm_title, model.name),
            listOfNotNull(
                stringResource(R.string.models_confirm_body, LocalResources.current.megabytes(model.downloadBytes)),
                if (metered) stringResource(R.string.models_confirm_metered) else null,
            ).joinToString("\n\n"),
            R.string.models_download,
            danger = false,
            onDismiss = { downloading = null },
        ) { manager.download(model.id) }
    }
    deleting?.takeIf { it in orphans }?.let { id ->
        ConfirmDialog(
            stringResource(R.string.models_delete_title, id),
            stringResource(R.string.models_orphan_delete_body),
            R.string.common_delete,
            onDismiss = { deleting = null },
        ) { manager.delete(id) }
    }
    manager.models.find { it.id == deleting }?.let { model ->
        ConfirmDialog(
            stringResource(R.string.models_delete_title, model.name),
            stringResource(R.string.models_delete_body),
            R.string.common_delete,
            onDismiss = { deleting = null },
        ) { manager.delete(model.id) }
    }
}

@Composable
private fun ModelCard(model: ModelInfo, state: ModelState, onDownload: () -> Unit, onDelete: () -> Unit) {
    val manager = LocalUi.current.services.models
    val resources = LocalResources.current
    AppCard {
        Column(Modifier.padding(16.dp), Arrangement.spacedBy(8.dp)) {
            Text(model.name, style = MaterialTheme.typography.titleMedium)
            Hint(
                listOfNotNull(
                    if (model.recommended) stringResource(R.string.models_recommended) else null,
                    stringResource(R.string.models_download_size, resources.megabytes(model.downloadBytes)),
                ).joinToString(" · "),
            )
            when (state) {
                ModelState.Missing -> MainButton(R.string.models_download, onClick = onDownload)
                is ModelState.Downloading -> {
                    if (state.total > 0) {
                        val done = state.received.toFloat() / state.total
                        LinearProgressIndicator({ done }, Modifier.fillMaxWidth())
                        Hint(
                            stringResource(
                                R.string.models_progress,
                                resources.megabytes(state.received),
                                resources.megabytes(state.total),
                                (done * 100).toInt(),
                            ),
                        )
                    } else {
                        LinearProgressIndicator(Modifier.fillMaxWidth())
                        Hint(resources.megabytes(state.received))
                    }
                    SideButton(R.string.common_cancel) { manager.cancel(model.id) }
                }
                ModelState.Installing -> {
                    LinearProgressIndicator(Modifier.fillMaxWidth())
                    Hint(stringResource(R.string.models_installing))
                }
                ModelState.Ready -> FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Hint(stringResource(R.string.models_ready), Modifier.padding(vertical = 12.dp), OkColor)
                    TextAction(R.string.common_delete, danger = true, onClick = onDelete)
                }
                is ModelState.Failed -> {
                    Hint(stringResource(state.reason.text()), color = MaterialTheme.colorScheme.error)
                    MainButton(R.string.common_retry, onClick = onDownload)
                }
            }
        }
    }
}
