package org.libreomi.app.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import java.util.UUID
import org.libreomi.app.R
import uniffi.weft.CoreException
import uniffi.weft.SpeakerProfile

const val MAX_SPEAKER_NAME_LENGTH = 80

fun newSpeakerProfileId(seed: String = UUID.randomUUID().toString()): String {
    val clean = seed.replace("-", "").take(8).ifEmpty { "00000000" }
    return "spk-$clean"
}

fun validateSpeakerProfileName(raw: String): String? =
    raw.trim().takeIf { it.isNotEmpty() && it.length <= MAX_SPEAKER_NAME_LENGTH }

fun sortedSpeakerProfiles(profiles: List<SpeakerProfile>): List<SpeakerProfile> =
    profiles.sortedWith(
        compareBy<SpeakerProfile> { it.name.ifBlank { it.id }.lowercase() }
            .thenBy { it.id },
    )

/** 전역 로컬 화자 이름 사전 화면. 임베딩 벡터와 이름은 기기 SQLite에만 남는다. */
@Composable
fun SpeakersScreen(onChanged: () -> Unit = {}) {
    val ui = LocalUi.current
    var profiles by remember { mutableStateOf<List<SpeakerProfile>>(emptyList()) }
    var loading by remember { mutableStateOf(true) }
    var loadError by remember { mutableStateOf<Problem?>(null) }
    var refreshTick by remember { mutableIntStateOf(0) }
    var adding by rememberSaveable { mutableStateOf(false) }
    var editingId by rememberSaveable { mutableStateOf<String?>(null) }
    var deletingId by rememberSaveable { mutableStateOf<String?>(null) }
    var deletingAll by rememberSaveable { mutableStateOf(false) }

    LaunchedEffect(refreshTick) {
        loading = true
        loadError = null
        try {
            profiles = sortedSpeakerProfiles(ui.data.io { speakerProfiles() })
        } catch (e: CoreException) {
            loadError = e.problem()
        } finally {
            loading = false
        }
    }

    val editing = editingId?.let { id -> profiles.find { it.id == id } }
    val deleting = deletingId?.let { id -> profiles.find { it.id == id } }

    Screen(
        stringResource(R.string.speakers_directory_title),
        floating = { AddButton(R.string.speakers_profile_add) { adding = true } },
    ) { padding ->
        Column(Modifier.padding(padding).fillMaxSize()) {
            when {
                loading -> Busy()
                loadError != null -> Placeholder(
                    R.drawable.ic_circle_exclamation_point,
                    stringResource(R.string.common_load_failed),
                    loadError?.detail.orEmpty(),
                ) { MainButton(R.string.common_retry) { refreshTick++ } }
                profiles.isEmpty() -> {
                    Column(Modifier.padding(horizontal = Space.l, vertical = Space.s)) {
                        SpeakerPrivacyNotice()
                    }
                    Column(Modifier.weight(1f)) {
                        Placeholder(
                            R.drawable.ic_users,
                            stringResource(R.string.speakers_directory_empty),
                            stringResource(R.string.speakers_directory_empty_hint),
                        )
                    }
                }
                else -> LazyColumn(
                    Modifier.fillMaxSize(),
                    contentPadding = ListPadding,
                    verticalArrangement = Arrangement.spacedBy(Space.s),
                ) {
                    item("notice") { SpeakerPrivacyNotice() }
                    items(profiles, key = { it.id }) { profile ->
                        SpeakerProfileCard(
                            profile = profile,
                            onEdit = { editingId = profile.id },
                            onDelete = { deletingId = profile.id },
                        )
                    }
                    item("delete-all") {
                        SideButton(
                            R.string.speakers_profile_delete_all,
                            Modifier.fillMaxWidth().padding(top = Space.s),
                        ) { deletingAll = true }
                    }
                }
            }
        }
    }

    if (adding) {
        SpeakerProfileDialog(
            titleRes = R.string.speakers_profile_add,
            initialName = "",
            onDismiss = { adding = false },
            onSave = { name ->
                val profile = SpeakerProfile(
                    id = newSpeakerProfileId(),
                    name = name,
                    embedding = emptyList(),
                    sampleCount = 0u,
                    updatedAt = System.currentTimeMillis(),
                )
                ui.act.run(R.string.speakers_profile_added) {
                    ui.data.io { saveSpeakerProfile(profile) }
                    refreshTick++
                    onChanged()
                }
            },
        )
    }
    if (editing != null) {
        SpeakerProfileDialog(
            titleRes = R.string.speakers_profile_edit,
            initialName = editing.name,
            onDismiss = { editingId = null },
            onSave = { name ->
                val updated = editing.copy(name = name, updatedAt = System.currentTimeMillis())
                ui.act.run(R.string.speakers_profile_updated) {
                    ui.data.io { saveSpeakerProfile(updated) }
                    refreshTick++
                    onChanged()
                }
            },
        )
    }
    if (deleting != null) {
        val label = deleting.name.ifBlank { deleting.id }
        ConfirmDialog(
            stringResource(R.string.speakers_profile_delete_title),
            stringResource(R.string.speakers_profile_delete_body, label),
            R.string.common_delete,
            onDismiss = { deletingId = null },
        ) {
            ui.act.run(R.string.common_deleted) {
                ui.data.io { deleteSpeakerProfile(deleting.id) }
                refreshTick++
                onChanged()
            }
        }
    }
    if (deletingAll) {
        ConfirmDialog(
            stringResource(R.string.speakers_profile_delete_all_title),
            stringResource(R.string.speakers_profile_delete_all_body, profiles.size),
            R.string.common_delete,
            onDismiss = { deletingAll = false },
        ) {
            ui.act.run(R.string.speakers_profile_deleted_all) {
                ui.data.io { deleteAllSpeakerProfiles() }
                refreshTick++
                onChanged()
            }
        }
    }
}

@Composable
private fun SpeakerPrivacyNotice() = NoticeCard(
    R.drawable.ic_shield_check,
    stringResource(R.string.speakers_directory_notice_title),
    MaterialTheme.colorScheme.primary,
    stringResource(R.string.speakers_directory_notice_body),
)

@Composable
private fun SpeakerProfileCard(
    profile: SpeakerProfile,
    onEdit: () -> Unit,
    onDelete: () -> Unit,
) {
    val statusText = if (profile.embedding.isEmpty()) {
        stringResource(R.string.speakers_profile_name_only)
    } else {
        stringResource(R.string.speakers_profile_samples, profile.sampleCount.toInt())
    }
    AppCard(Modifier.clickable(role = Role.Button, onClick = onEdit)) {
        Row(
            Modifier.fillMaxWidth().padding(start = Space.l, end = Space.s, top = Space.m, bottom = Space.m),
            horizontalArrangement = Arrangement.spacedBy(Space.s),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(Space.hair)) {
                Text(
                    profile.name.ifBlank { profile.id },
                    style = MaterialTheme.typography.titleMedium,
                )
                Hint(statusText)
                Hint(stringResource(R.string.speakers_profile_id, profile.id))
            }
            IconAction(R.drawable.ic_pencil, R.string.common_edit, onClick = onEdit)
            IconAction(R.drawable.ic_trash, R.string.common_delete, onClick = onDelete)
        }
    }
}

@Composable
private fun SpeakerProfileDialog(
    titleRes: Int,
    initialName: String,
    onDismiss: () -> Unit,
    onSave: (String) -> Unit,
) {
    var draft by rememberSaveable(initialName) { mutableStateOf(initialName) }
    val valid = validateSpeakerProfileName(draft)
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(titleRes)) },
        text = {
            OutlinedTextField(
                draft,
                { draft = it },
                Modifier.fillMaxWidth(),
                label = { Text(stringResource(R.string.speakers_profile_name_label)) },
                singleLine = true,
            )
        },
        dismissButton = { TextAction(R.string.common_cancel, onClick = onDismiss) },
        confirmButton = {
            TextAction(R.string.common_save, enabled = valid != null && valid != initialName.trim()) {
                val clean = valid ?: return@TextAction
                onDismiss()
                onSave(clean)
            }
        },
    )
}
