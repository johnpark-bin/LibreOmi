package org.libreomi.app.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Chat
import androidx.compose.material.icons.filled.BatteryAlert
import androidx.compose.material.icons.filled.BatteryFull
import androidx.compose.material.icons.filled.CloudOff
import androidx.compose.material.icons.filled.Mic
import androidx.compose.material.icons.filled.PrivacyTip
import androidx.compose.material.icons.filled.Stop
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import org.libreomi.app.R
import org.libreomi.app.device.DeviceLink
import org.libreomi.app.device.DeviceState
import org.libreomi.app.device.ScanState
import org.libreomi.app.session.SessionProblem
import uniffi.libreomi.FailureKind
import uniffi.libreomi.Link
import uniffi.libreomi.Segment
import uniffi.libreomi.SessionSnapshot
import uniffi.libreomi.Source
import uniffi.libreomi.State

@Composable
fun LiveScreen() {
    val ui = LocalUi.current
    val device by ui.services.device.state.collectAsStateWithLifecycle()
    val scan by ui.services.device.scan.collectAsStateWithLifecycle()
    val snapshot by ui.services.session.snapshot.collectAsStateWithLifecycle()
    val problem by ui.services.session.problem.collectAsStateWithLifecycle()
    val gaps = rememberGaps()
    val session = snapshot?.takeIf { it.state != State.IDLE }

    Screen(
        stringResource(R.string.app_name),
        canGoBack = false,
        navigation = { device.battery?.let { BatteryBadge(it) } },
        actions = {
            IconAction(Icons.AutoMirrored.Filled.Chat, R.string.chat_title) { ui.go(Routes.CHAT) }
            IconAction(Icons.Default.PrivacyTip, R.string.privacy_title) { ui.go(Routes.PRIVACY) }
        },
        // 기기가 없으면 카드가 할 일을 안내한다.
        bottom = if (session != null || device.link == DeviceLink.CONNECTED) ({ Controls(session) }) else null,
    ) { padding ->
        val list = rememberLazyListState()
        FollowNewSegments(list, session)
        // 목록은 위에 끼어든 카드를 가린 채 자리를 지킨다. 새 문제와 빠진 구성은 보여야 한다.
        LaunchedEffect(problem) { if (problem != null) list.scrollToItem(0) }
        LaunchedEffect(gaps.isNotEmpty()) { if (session == null) list.scrollToItem(0) }
        LazyColumn(
            Modifier.padding(padding).fillMaxSize().padding(horizontal = 16.dp),
            list,
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            problem?.let { item("problem") { ProblemCard(it) } }
            // 시작하지 못한 이유가 곧 빠진 구성이라 두 번 보이지 않는다.
            if (gaps.isNotEmpty() && problem !is SessionProblem.Start) item("gaps") { GapsCard(gaps) }
            if (session != null) {
                session(session)
            } else {
                idle(device, scan)
            }
            item("end") { Box(Modifier.size(1.dp)) }
        }
    }
}

@Composable
private fun BatteryBadge(percent: Int) {
    val low = percent <= 20
    val label = stringResource(if (low) R.string.live_battery_low else R.string.live_battery, percent)
    Row(
        Modifier.padding(start = 12.dp).semantics(mergeDescendants = true) { contentDescription = label },
        verticalAlignment = Alignment.CenterVertically,
    ) {
        val tint = if (low) MaterialTheme.colorScheme.error else OkColor
        Icon(if (low) Icons.Default.BatteryAlert else Icons.Default.BatteryFull, null, Modifier.size(20.dp), tint)
        Text(stringResource(R.string.percent, percent), style = MaterialTheme.typography.labelMedium)
    }
}

/** 맨 아래를 보고 있을 때만 새 조각을 따라간다. 위로 올려 읽는 중이면 그대로 둔다. */
@Composable
private fun FollowNewSegments(list: LazyListState, session: SessionSnapshot?) {
    val nearEnd by remember(list) {
        derivedStateOf {
            val last = list.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0
            last >= list.layoutInfo.totalItemsCount - 3
        }
    }
    val count = session?.segments?.size ?: 0
    LaunchedEffect(count, session?.partial) {
        val last = list.layoutInfo.totalItemsCount - 1
        if (count > 0 && nearEnd && !list.isScrollInProgress && last >= 0) list.animateScrollToItem(last)
    }
}

// --- 문제와 준비 --------------------------------------------------------------

@Composable
private fun ProblemCard(problem: SessionProblem) {
    val ui = LocalUi.current
    val context = LocalContext.current
    val shown = problem.problem()
    val failure = (problem as? SessionProblem.Start)?.failure ?: (problem as? SessionProblem.Transcriber)?.failure
    NoticeCard(
        Icons.Default.Warning,
        stringResource(shown.text),
        MaterialTheme.colorScheme.error,
        listOfNotNull(
            shown.detail?.ifBlank { null },
            if (problem is SessionProblem.Transcriber) stringResource(R.string.problem_audio_kept) else null,
        ).joinToString("\n"),
    ) {
        when {
            problem == SessionProblem.MicrophonePermission ->
                TextAction(R.string.common_open_settings) { context.openAppSettings() }
            failure?.kind == FailureKind.NOT_CONFIGURED || failure?.kind == FailureKind.PERMANENT ->
                TextAction(R.string.processing_open) { ui.go(Routes.PROCESSING) }
        }
        TextAction(R.string.common_close) { ui.services.session.dismissProblem() }
    }
}

@Composable
private fun GapsCard(gaps: List<Gap>) {
    val ui = LocalUi.current
    val lines = gaps.map { stringResource(it.text) }
    // 전사를 못 하는 것과 요약만 못 하는 것은 다르다.
    val title = if (gaps.any { it.blocksSpeech }) R.string.live_gap_speech else R.string.live_gap_summary
    NoticeCard(Icons.Default.Warning, stringResource(title), detail = lines.joinToString("\n")) {
        TextAction(R.string.processing_open) { ui.go(Routes.PROCESSING) }
    }
}

// --- 쉬는 중 ------------------------------------------------------------------

private fun LazyListScope.idle(device: DeviceState, scan: ScanState) {
    if (device.link != DeviceLink.CONNECTED) {
        item("intro") {
            Column(Modifier.padding(vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(stringResource(R.string.live_start_title), style = MaterialTheme.typography.titleLarge)
                Hint(stringResource(R.string.live_start_body))
            }
        }
    }
    item("omi") { OmiCard(device, scan) }
    if (device.link != DeviceLink.CONNECTED) {
        items(scan.found, key = { "found-${it.id}" }) { found ->
            val ui = LocalUi.current
            val connect = rememberBatteryPrompt { ui.services.device.connect(found.id, found.name) }
            AppCard {
                Line(
                    found.name.ifBlank { stringResource(R.string.device_unknown) },
                    stringResource(R.string.device_found_detail, found.id, found.rssi),
                    trailing = { TextAction(R.string.device_connect, enabled = !device.busy, onClick = connect) },
                )
            }
        }
    }
    item("phone") { PhoneMicCard() }
}

private val DeviceState.busy get() = link == DeviceLink.CONNECTING

@Composable
private fun OmiCard(device: DeviceState, scan: ScanState) {
    val ui = LocalUi.current
    val controller = ui.services.device
    val scanNow = rememberPermission(Need.BLUETOOTH) { controller.startScan() }
    val reconnect = rememberPermission(
        Need.BLUETOOTH,
        rememberBatteryPrompt { controller.connect(device.id, device.name) },
    )
    AppCard {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(
                device.name.ifBlank { stringResource(R.string.device_omi) },
                style = MaterialTheme.typography.titleMedium,
            )
            Hint(
                stringResource(
                    when (device.link) {
                        DeviceLink.CONNECTED -> R.string.device_connected
                        DeviceLink.CONNECTING -> R.string.device_connecting
                        DeviceLink.RECONNECTING -> R.string.device_reconnecting
                        DeviceLink.DISCONNECTED ->
                            if (device.id.isEmpty()) R.string.device_omi_hint else R.string.device_saved
                    },
                ),
                Modifier.semantics { liveRegion = LiveRegionMode.Polite },
            )
            val error = device.error ?: scan.error
            if (error != null) Hint(stringResource(error.text()), color = MaterialTheme.colorScheme.error)
            if (device.busy || scan.running) LinearProgressIndicator(Modifier.fillMaxWidth())
            if (scan.running) Hint(stringResource(R.string.device_scanning))

            var searched by rememberSaveable { mutableStateOf(false) }
            LaunchedEffect(scan.running) { if (scan.running) searched = true }
            if (searched && !scan.running && scan.found.isEmpty() && scan.error == null &&
                device.link == DeviceLink.DISCONNECTED
            ) {
                Hint(stringResource(R.string.device_scan_empty))
            }
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                when (device.link) {
                    DeviceLink.CONNECTED -> {
                        SideButton(R.string.device_settings) { ui.go(Routes.DEVICE) }
                        SideButton(R.string.device_disconnect) { controller.disconnect() }
                    }
                    DeviceLink.CONNECTING, DeviceLink.RECONNECTING ->
                        SideButton(R.string.common_cancel) { controller.disconnect() }
                    DeviceLink.DISCONNECTED -> {
                        if (device.id.isNotEmpty()) MainButton(R.string.device_connect, onClick = reconnect)
                        if (scan.running) {
                            SideButton(R.string.device_scan_stop) { controller.stopScan() }
                        } else if (device.id.isEmpty()) {
                            MainButton(R.string.device_scan, onClick = scanNow)
                        } else {
                            SideButton(R.string.device_scan, onClick = scanNow)
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun PhoneMicCard() = AppCard {
    val start = rememberStartListening(Source.PHONE_MIC)
    Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(stringResource(R.string.source_phone), style = MaterialTheme.typography.titleMedium)
        Hint(stringResource(R.string.live_phone_hint))
        SideButton(R.string.live_phone_start, onClick = start)
    }
}

// --- 듣는 중 ------------------------------------------------------------------

private fun LazyListScope.session(session: SessionSnapshot) {
    item("status") { StatusCard(session) }
    if (session.segments.isEmpty() && session.partial.isEmpty()) {
        item("waiting") {
            Column(
                Modifier.fillMaxWidth().padding(vertical = 48.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Icon(Icons.Default.Mic, null, Modifier.size(48.dp), MaterialTheme.colorScheme.onSurfaceVariant)
                Hint(stringResource(R.string.live_waiting))
            }
        }
        return
    }
    item("count") {
        FlowRow(Modifier.fillMaxWidth(), Arrangement.SpaceBetween) {
            Heading(R.string.live_current)
            Hint(stringResource(R.string.live_segments, session.segments.size), Modifier.padding(top = 8.dp))
        }
    }
    items(session.segments.size) { SegmentRow(session.segments[it]) }
    if (session.partial.isNotEmpty()) {
        item("partial") {
            val label = stringResource(R.string.live_partial, session.partial)
            Text(
                session.partial,
                Modifier.padding(start = 44.dp).semantics { contentDescription = label },
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                fontStyle = FontStyle.Italic,
            )
        }
    }
}

@Composable
private fun StatusCard(session: SessionSnapshot) {
    val preparing = session.state == State.STARTING || session.state == State.STOPPING
    val (title, hint) = when {
        session.state == State.STARTING -> R.string.live_starting to R.string.live_starting_hint
        session.state == State.STOPPING -> R.string.live_stopping to R.string.live_stopping_hint
        session.link == Link.DOWN -> R.string.live_down to R.string.live_down_hint
        session.link == Link.CONNECTING -> R.string.live_connecting to R.string.live_down_hint
        else -> R.string.live_listening to R.string.live_listening_hint
    }
    AppCard {
        Row(
            Modifier.padding(16.dp).semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite },
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            when {
                preparing -> CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.dp)
                session.link != Link.READY -> Icon(Icons.Default.CloudOff, null, tint = WarnColor)
                else -> Icon(Icons.Default.Mic, null, tint = OkColor)
            }
            Column {
                Text(stringResource(title), style = MaterialTheme.typography.titleMedium)
                Hint(stringResource(session.source.label()))
                Hint(stringResource(hint))
            }
        }
    }
}

@Composable
fun SegmentRow(segment: Segment, trailing: @Composable () -> Unit = {}) = Row(
    Modifier.fillMaxWidth().padding(vertical = 4.dp),
    horizontalArrangement = Arrangement.spacedBy(12.dp),
) {
    val speaker = segment.speakerId.toInt() + 1
    val label = stringResource(R.string.speaker, speaker)
    Box(
        Modifier.size(32.dp).background(SpeakerColors[segment.speakerId.mod(SpeakerColors.size)], CircleShape)
            .semantics(mergeDescendants = true) { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        // 배지는 장식이라 글자 크기를 따라 커지지 않는다. 이름은 설명이 읽어 준다.
        Text("$speaker", color = Color.Black, style = MaterialTheme.typography.labelMedium, maxLines = 1)
    }
    Text(segment.text, Modifier.weight(1f).padding(top = 4.dp))
    trailing()
}

@Composable
private fun Controls(session: SessionSnapshot?) {
    val ui = LocalUi.current
    val controller = ui.services.session
    if (session == null) {
        val start = rememberStartListening(Source.OMI)
        ControlBar { BigButton(R.string.live_start, stop = false, enabled = true, onClick = start) }
        return
    }
    val stopping = session.state == State.STOPPING
    ControlBar {
        // 조각을 따라 내려가면 위의 상태 카드가 보이지 않는다.
        if (session.link == Link.DOWN && !stopping && session.segments.isNotEmpty()) Hint(stringResource(R.string.live_down), color = WarnColor)
        if (session.segments.isNotEmpty() || session.partial.isNotEmpty()) {
            SideButton(R.string.live_save_now, Modifier.fillMaxWidth(), !stopping) { controller.saveNow() }
        }
        BigButton(R.string.live_stop, stop = true, enabled = !stopping) { controller.stop() }
    }
}

@Composable
private fun ControlBar(content: @Composable () -> Unit) =
    Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) { content() }

@Composable
private fun BigButton(label: Int, stop: Boolean, enabled: Boolean, onClick: () -> Unit) = Button(
    onClick,
    Modifier.fillMaxWidth().heightIn(min = 56.dp),
    enabled,
    MaterialTheme.shapes.small,
    ButtonDefaults.buttonColors(
        containerColor = MaterialTheme.colorScheme.run { if (stop) errorContainer else primaryContainer },
        contentColor = MaterialTheme.colorScheme.run { if (stop) onErrorContainer else onPrimaryContainer },
    ),
) {
    Icon(if (stop) Icons.Default.Stop else Icons.Default.Mic, null, Modifier.padding(end = 8.dp))
    Text(stringResource(label))
}
