package org.libreomi.app.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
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
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.withStyle
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import org.libreomi.app.R
import uniffi.weft.Backend
import uniffi.weft.ModelStatus
import uniffi.weft.ServerProfile
import uniffi.weft.Settings

@Composable
fun ServersScreen() {
    val ui = LocalUi.current
    val settings by ui.data.settings.collectAsStateWithLifecycle()
    val servers = remember(settings) { effectiveServers(settings) }
    val serverTokens = rememberServerTokens(servers).orEmpty()
    fun save(change: Settings.() -> Settings) = ui.act.run { ui.data.updateSettings(change) }
    val lockReason = settings.egressPolicy.backendLockReason(Backend.SERVER)

    CardScreen(stringResource(R.string.servers_title)) {
        if (lockReason != null) {
            NoticeCard(
                R.drawable.ic_shield_check,
                stringResource(lockReason),
                MaterialTheme.colorScheme.warn,
                stringResource(R.string.egress_section_locked),
            ) {
                TextAction(R.string.processing_open) { ui.go(Routes.PROCESSING) }
            }
        }
        ServerSection(settings, servers, serverTokens, ::save)
        Hint(stringResource(R.string.processing_note))
    }
}

@Composable
private fun ServerSection(
    settings: Settings,
    servers: List<ServerProfile>,
    serverTokens: Set<String>,
    save: (Settings.() -> Settings) -> Unit,
) {
    var adding by rememberSaveable { mutableStateOf(false) }
    var expandedIds by remember { mutableStateOf<Set<String>>(emptySet()) }
    val activeRanks = remember(servers) { servers.activeServerRanks() }

    Section(R.string.servers_list_heading) {
        if (!settings.usesBackend(Backend.SERVER)) {
            Hint(
                stringResource(R.string.servers_not_selected_hint),
                Modifier.padding(horizontal = Space.l, vertical = Space.s),
            )
        }
        Column(Modifier.padding(Space.l), Arrangement.spacedBy(Space.s)) {
            Hint(stringResource(R.string.server_section_hint))
            SideButton(R.string.server_add, Modifier.fillMaxWidth()) { adding = true }
            if (servers.isEmpty()) Hint(stringResource(R.string.server_empty))
        }
        servers.forEachIndexed { index, profile ->
            key(profile.id) {
                val expanded = servers.size == 1 || profile.id in expandedIds
                ServerProfileEditor(
                    index = index,
                    total = servers.size,
                    profile = profile,
                    activeRank = activeRanks[profile.id],
                    hasToken = profile.id in serverTokens,
                    expanded = expanded,
                    canToggleExpand = servers.size > 1,
                    onToggleExpand = {
                        expandedIds = if (profile.id in expandedIds) expandedIds - profile.id else expandedIds + profile.id
                    },
                    onMove = { delta -> save { withServers(servers.moveServer(profile.id, delta)) } },
                    onUpdate = { change -> save { withServers(servers.updateServer(profile.id, change)) } },
                    onDelete = {
                        expandedIds = expandedIds - profile.id
                        save { withServers(servers.removeServer(profile.id)) }
                    },
                )
            }
        }
    }
    if (adding) {
        AddServerDialog(
            onDismiss = { adding = false },
            onAdd = { name, url ->
                val newProfile = ServerProfile(
                    id = newServerProfileId(servers),
                    name = name.trim(),
                    url = normalizeServerUrl(url),
                    enabled = true,
                )
                adding = false
                expandedIds = expandedIds + newProfile.id
                save { withServers(servers + newProfile) }
            },
        )
    }
}

@Composable
private fun ServerProfileEditor(
    index: Int,
    total: Int,
    profile: ServerProfile,
    activeRank: Int?,
    hasToken: Boolean,
    expanded: Boolean,
    canToggleExpand: Boolean,
    onToggleExpand: () -> Unit,
    onMove: (Int) -> Unit,
    onUpdate: ((ServerProfile) -> ServerProfile) -> Unit,
    onDelete: () -> Unit,
) {
    val resources = LocalResources.current
    var removing by remember(profile.id) { mutableStateOf(false) }
    val display = profile.displayLabel()
    val stateText = when {
        !profile.enabled -> stringResource(R.string.server_status_disabled)
        activeRank == 1 -> stringResource(R.string.server_status_primary_live)
        activeRank != null -> stringResource(R.string.server_status_ranked, activeRank)
        else -> stringResource(R.string.server_status_enabled)
    }
    val tokenText = stringResource(if (hasToken) R.string.server_status_token_saved else R.string.server_status_no_token)
    val warnNoToken = !expanded && profile.enabled && !hasToken
    val warnColor = MaterialTheme.colorScheme.warn
    val subtitle = buildAnnotatedString {
        append(stateText)
        append(" · ")
        if (warnNoToken) {
            withStyle(SpanStyle(color = warnColor)) { append(tokenText) }
        } else {
            append(tokenText)
        }
        if (!expanded && profile.url.isNotBlank() && profile.name.isNotBlank()) {
            append(" · ")
            append(profile.url)
        }
    }

    Column(Modifier.fillMaxWidth()) {
        Row(
            Modifier.fillMaxWidth()
                .then(if (canToggleExpand) Modifier.clickable(role = Role.Button, onClick = onToggleExpand) else Modifier)
                .padding(horizontal = Space.l, vertical = Space.m),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f)) {
                Text(stringResource(R.string.server_item_title, index + 1, display), style = MaterialTheme.typography.titleMedium)
                Text(
                    subtitle,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    style = MaterialTheme.typography.bodyMedium,
                )
            }
        }
        FlowRow(
            Modifier.fillMaxWidth().padding(horizontal = Space.s),
            horizontalArrangement = Arrangement.End,
            itemVerticalAlignment = Alignment.CenterVertically,
        ) {
            if (total > 1) {
                IconAction(
                    R.drawable.ic_chevron_right,
                    R.string.fallback_move_up,
                    enabled = index > 0,
                    iconModifier = Modifier.rotate(-90f),
                ) { onMove(-1) }
                IconAction(
                    R.drawable.ic_chevron_right,
                    R.string.fallback_move_down,
                    enabled = index < total - 1,
                    iconModifier = Modifier.rotate(90f),
                ) { onMove(1) }
            }
            if (canToggleExpand) {
                TextAction(if (expanded) R.string.server_hide_details else R.string.server_edit, onClick = onToggleExpand)
            }
            IconAction(R.drawable.ic_trash, R.string.common_delete) { removing = true }
        }
        if (expanded) {
            SwitchLine(stringResource(R.string.server_enabled), null, profile.enabled) { checked ->
                onUpdate { it.copy(enabled = checked) }
            }
            SettingField(R.string.server_name, profile.name, hint = R.string.server_name_hint) { name ->
                onUpdate { it.copy(name = name) }
            }
            SettingField(R.string.server_address, profile.url, url = true, hint = R.string.server_address_hint) { url ->
                onUpdate { it.copy(url = normalizeServerUrl(url)) }
            }
            ServerTokenField(profile.id, display, hasToken)
            ConnectionTest(
                hasToken && profile.url.isNotBlank(),
                listOf(profile.id, profile.url, hasToken),
                { testServerProfile(profile.id) },
            ) { info ->
                val overloaded = info.queue?.overloaded == true
                val lines = buildList {
                    add(stringResource(R.string.server_stt, info.stt.describe()))
                    add(stringResource(R.string.server_llm, info.llm.describe()))
                    info.queue?.let { add(queueInfoSummary(resources, it)) }
                }.joinToString("\n")
                NoticeCard(
                    if (overloaded) R.drawable.ic_triangle_exclamation_point else R.drawable.ic_circle_check,
                    stringResource(R.string.server_ok, info.name, info.version),
                    if (overloaded) MaterialTheme.colorScheme.warn else MaterialTheme.colorScheme.ok,
                    lines,
                )
            }
        }
    }
    if (removing) {
        ConfirmDialog(
            stringResource(R.string.server_delete_title, display),
            stringResource(R.string.server_delete_body),
            R.string.common_delete,
            onDismiss = { removing = false },
            onConfirm = onDelete,
        )
    }
}

@Composable
private fun AddServerDialog(onDismiss: () -> Unit, onAdd: (String, String) -> Unit) {
    var name by rememberSaveable { mutableStateOf("") }
    var url by rememberSaveable { mutableStateOf("") }
    val check = checkUrl(url)
    val note = when (check) {
        UrlCheck.INVALID -> R.string.url_invalid
        UrlCheck.INSECURE -> R.string.url_insecure
        else -> R.string.server_address_hint
    }
    val canAdd = url.isNotBlank() && check != UrlCheck.INVALID
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.server_add_title)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(Space.s)) {
                OutlinedTextField(
                    name,
                    { name = it },
                    Modifier.fillMaxWidth(),
                    label = { Text(stringResource(R.string.server_name)) },
                    supportingText = { Text(stringResource(R.string.server_name_hint)) },
                    singleLine = true,
                )
                OutlinedTextField(
                    url,
                    { url = it },
                    Modifier.fillMaxWidth(),
                    label = { Text(stringResource(R.string.server_address)) },
                    supportingText = { Text(stringResource(note)) },
                    isError = check == UrlCheck.INVALID,
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, keyboardType = KeyboardType.Uri),
                )
            }
        },
        dismissButton = { TextAction(R.string.common_cancel, onClick = onDismiss) },
        confirmButton = {
            TextAction(R.string.server_add, enabled = canAdd) { onAdd(name, url) }
        },
    )
}

@Composable
private fun ServerTokenField(serverId: String, serverLabel: String, stored: Boolean) {
    val ui = LocalUi.current
    val label = stringResource(R.string.server_token)
    SecretInputField(
        stateKey = "server_token:$serverId",
        label = label,
        deleteTitle = stringResource(R.string.secret_delete_title, serverLabel),
        stored = stored,
        optional = false,
        sourceHint = R.string.secret_from_server,
        onSave = { value -> ui.data.io { setServerToken(serverId, value) } },
        onDelete = { ui.data.io { setServerToken(serverId, "") } },
    )
}

@Composable
private fun ModelStatus.describe(): String = when {
    model.isBlank() -> stringResource(R.string.server_no_model)
    ready -> stringResource(R.string.server_model_ready, model)
    else -> stringResource(R.string.server_model_not_ready, model)
}
