package org.libreomi.app.ui

import android.content.ClipData
import android.os.Build
import android.os.PersistableBundle
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.toClipEntry
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.launch
import org.libreomi.app.R
import uniffi.libreomi.McpFailure

/** 다른 기기의 AI 클라이언트가 기록을 읽게 한다. */
@Composable
fun McpScreen() {
    val ui = LocalUi.current
    val server = ui.services.mcp
    val scope = rememberCoroutineScope()
    val copyText = rememberCopy()
    val settings by ui.data.settings.collectAsStateWithLifecycle()
    val state by server.state.collectAsStateWithLifecycle()
    // 저장 상태에 토큰이 평문으로 들어가면 안 된다. 화면을 돌리면 사라지고 새로 만들면 된다.
    var token by remember { mutableStateOf<String?>(null) }
    var replacing by rememberSaveable { mutableStateOf(false) }
    var revoking by rememberSaveable { mutableStateOf(false) }
    fun issue() = ui.act.run { token = server.issueToken() }

    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { scope.launch { server.refresh() } }
    CardScreen(stringResource(R.string.mcp_title)) {
        Hint(stringResource(R.string.mcp_about))
        Section(R.string.mcp_server) {
            SwitchLine(stringResource(R.string.mcp_enable), stringResource(R.string.mcp_enable_hint), settings.mcpEnabled) { on ->
                ui.act.run { ui.data.updateSettings { copy(mcpEnabled = on) } }
            }
            val url = state.url
            if (settings.mcpEnabled) {
                if (url != null) {
                    Line(stringResource(R.string.mcp_address), url)
                    Actions { TextAction(R.string.mcp_copy_address) { copyText(url, false) } }
                } else {
                    Line(
                        stringResource(R.string.mcp_not_open),
                        stringResource(state.failure?.text() ?: R.string.mcp_no_address),
                        R.drawable.ic_triangle_exclamation_point,
                    )
                }
            }
        }
        Section(R.string.mcp_token) {
            Line(stringResource(if (state.hasToken) R.string.mcp_token_ready else R.string.mcp_token_none), stringResource(R.string.mcp_token_hint))
            Actions {
                if (state.hasToken) TextAction(R.string.mcp_token_revoke, danger = true) { revoking = true }
                TextAction(if (state.hasToken) R.string.mcp_token_replace else R.string.mcp_token_create) {
                    if (state.hasToken) replacing = true else issue()
                }
            }
        }
        Hint(stringResource(R.string.mcp_reach))
    }
    token?.let { value ->
        AlertDialog(
            // 바깥을 잘못 눌러 잃지 않게 버튼으로만 닫는다.
            onDismissRequest = {},
            title = { Text(stringResource(R.string.mcp_token_new)) },
            text = {
                Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(Space.m)) {
                    Text(stringResource(R.string.mcp_token_once))
                    Text(value, fontFamily = FontFamily.Monospace)
                }
            },
            dismissButton = { TextAction(R.string.mcp_token_copy) { copyText(value, true) } },
            confirmButton = { TextAction(R.string.mcp_token_done) { token = null } },
        )
    }
    if (replacing) {
        ConfirmDialog(
            stringResource(R.string.mcp_replace_title),
            stringResource(R.string.mcp_replace_body),
            R.string.mcp_token_replace,
            onDismiss = { replacing = false },
        ) { issue() }
    }
    if (revoking) {
        ConfirmDialog(
            stringResource(R.string.mcp_revoke_title),
            stringResource(R.string.mcp_revoke_body),
            R.string.mcp_token_revoke,
            onDismiss = { revoking = false },
        ) { ui.act.run { server.revokeToken() } }
    }
}

@StringRes
private fun McpFailure.text(): Int = when (this) {
    is McpFailure.NotTailnet, is McpFailure.AddressUnavailable -> R.string.mcp_no_address
    is McpFailure.PortInUse -> R.string.mcp_port_in_use
    is McpFailure.Other -> R.string.mcp_failed
}

/** 비밀이면 클립보드 미리보기에 내용을 보이지 않게 한다. */
@Composable
private fun rememberCopy(): (String, Boolean) -> Unit {
    val ui = LocalUi.current
    val clipboard = LocalClipboard.current
    val scope = rememberCoroutineScope()
    return { value, secret ->
        val clip = ClipData.newPlainText("LibreOmi", value)
        // ClipDescription.EXTRA_IS_SENSITIVE는 API 33부터지만 값은 앞의 판에서도 쓸 수 있다.
        if (secret) clip.description.extras = PersistableBundle().apply { putBoolean("android.content.extra.IS_SENSITIVE", true) }
        scope.launch {
            clipboard.setClipEntry(clip.toClipEntry())
            // Android 13부터는 시스템이 복사했다고 알린다.
            if (Build.VERSION.SDK_INT < 33) ui.act.show(R.string.battery_copied)
        }
    }
}
