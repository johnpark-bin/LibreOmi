package org.libreomi.app.ui

import android.content.ClipData
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.platform.toClipEntry
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontStyle
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.launch
import org.libreomi.app.R
import org.libreomi.app.device.DeviceLink
import org.libreomi.app.device.DeviceOverview
import org.libreomi.app.device.DeviceState
import org.libreomi.app.device.ScanState
import org.libreomi.app.device.SdState
import org.libreomi.app.device.StorageWarning
import org.libreomi.app.device.backlogSeconds
import org.libreomi.app.device.storageWarning
import org.libreomi.app.platform.rememberAudioImporter
import org.libreomi.app.session.SessionProblem
import uniffi.weft.EgressPolicy
import uniffi.weft.FailureKind
import uniffi.weft.Link
import uniffi.weft.Segment
import uniffi.weft.SessionSnapshot
import uniffi.weft.Source
import uniffi.weft.State

@Composable
fun LiveScreen() {
    val ui = LocalUi.current
    val device by ui.services.device.state.collectAsStateWithLifecycle()
    val overview by ui.services.device.overview.collectAsStateWithLifecycle()
    val scan by ui.services.device.scan.collectAsStateWithLifecycle()
    val snapshot by ui.services.session.snapshot.collectAsStateWithLifecycle()
    val problem by ui.services.session.problem.collectAsStateWithLifecycle()
    val paused by ui.services.session.paused.collectAsStateWithLifecycle()
    val settings by ui.data.settings.collectAsStateWithLifecycle()
    val gaps = rememberGaps()
    val session = snapshot?.takeIf { it.state != State.IDLE }
    val observedStartMs = rememberSaveable(session?.conversationId) { System.currentTimeMillis() }
    val recordingStartMs = remember(session?.conversationId, session?.segments?.firstOrNull()?.startAt, observedStartMs) {
        session?.let { TimeFormats.resolveLiveStartMs(observedStartMs, it.segments) }
    }

    val adaptive = LocalWindowAdaptiveInfo.current
    val twoColumn = adaptive.useLiveTwoColumn
    val tall = adaptive.heightClass != HeightClass.COMPACT
    val connected = device.link == DeviceLink.CONNECTED
    val importAudio = rememberAudioImporter()

    Screen(
        stringResource(R.string.app_name),
        canGoBack = false,
        actions = {
            device.battery?.let { BatteryBadge(it) }
            IconAction(R.drawable.ic_upload, R.string.import_audio_action, onClick = importAudio)
            IconAction(R.drawable.ic_message_circle, R.string.chat_title) { ui.go(Routes.CHAT) }
            IconAction(R.drawable.ic_shield_check, R.string.privacy_title) { ui.go(Routes.PRIVACY) }
        },
        // 기기가 없으면 카드가 할 일을 안내한다. 2열에서는 좌측 제어 패널 하단에 둔다.
        bottom = if (!twoColumn && (session != null || connected)) ({ Controls(session, paused) }) else null,
        maxContentWidth = if (twoColumn) null else Sizes.content,
    ) { padding ->
        val list = rememberLazyListState()
        FollowNewSegments(list, session, problem)
        // 목록은 위에 끼어든 카드를 가린 채 자리를 지킨다. 새 문제와 빠진 구성은 보여야 한다.
        LaunchedEffect(problem) { if (problem != null) list.scrollToItem(0) }
        // 듣기를 멈추면 목록이 바뀐다. 전사문의 끝에 머물면 첫 안내가 가려진다.
        LaunchedEffect(gaps.isNotEmpty(), session == null) { if (session == null) list.scrollToItem(0) }
        if (twoColumn) {
            Row(
                Modifier.padding(padding).fillMaxSize().padding(horizontal = Space.l, vertical = Space.s),
                horizontalArrangement = Arrangement.spacedBy(Space.l),
            ) {
                Column(Modifier.weight(0.44f).fillMaxHeight(), verticalArrangement = Arrangement.spacedBy(Space.s)) {
                    Column(
                        Modifier.weight(1f).verticalScroll(rememberScrollState()),
                        verticalArrangement = Arrangement.spacedBy(Space.m),
                    ) {
                        StatusCard(session, paused, recordingStartMs)
                        if (settings.egressPolicy != EgressPolicy.STANDARD) {
                            EgressPolicyBadge(settings.egressPolicy) { ui.go(Routes.PROCESSING) }
                        }
                        if (connected) BacklogCard(overview)
                        problem?.let { ProblemCard(it) }
                        if (gaps.isNotEmpty() && problem !is SessionProblem.Start) GapsCard(gaps)
                        overview.storageWarning?.let { StorageWarningCard(it, overview) }
                        if (session == null && paused && !connected && device.id.isNotEmpty()) {
                            PausedCard()
                        }
                    }
                    if (session != null || connected) {
                        Controls(session, paused, horizontal = !tall)
                    }
                }
                LazyColumn(
                    Modifier.weight(0.56f).fillMaxHeight(),
                    list,
                    verticalArrangement = Arrangement.spacedBy(Space.m),
                ) {
                    if (session != null && recordingStartMs != null) {
                        session(session, recordingStartMs)
                    } else {
                        idle(device, overview, scan, paused, includePaused = false)
                    }
                    item("end") { Spacer(Modifier.size(Space.hair)) }
                }
            }
        } else {
            Column(
                Modifier.padding(padding).fillMaxSize().padding(start = Space.l, end = Space.l, top = Space.s),
                verticalArrangement = Arrangement.spacedBy(Space.m),
            ) {
                // 목록과 함께 밀려 올라가지 않는다. 듣고 있는지는 늘 보여야 한다.
                // 눕힌 화면은 낮아서, 듣는 중임을 보이는 카드만 남기고 나머지는 목록과 함께 민다.
                val pinStatus = session != null || (connected && tall)
                if (pinStatus) StatusCard(session, paused, recordingStartMs)
                if (settings.egressPolicy != EgressPolicy.STANDARD) {
                    EgressPolicyBadge(settings.egressPolicy) { ui.go(Routes.PROCESSING) }
                }
                if (connected && tall) BacklogCard(overview)
                LazyColumn(Modifier.weight(1f), list, verticalArrangement = Arrangement.spacedBy(Space.m)) {
                    if (connected && !pinStatus) item("status") { StatusCard(null, paused, null) }
                    if (connected && !tall) item("backlog") { BacklogCard(overview) }
                    problem?.let { item("problem") { ProblemCard(it) } }
                    // 시작하지 못한 이유가 곧 빠진 구성이라 두 번 보이지 않는다.
                    if (gaps.isNotEmpty() && problem !is SessionProblem.Start) item("gaps") { GapsCard(gaps) }
                    overview.storageWarning?.let { item("storage") { StorageWarningCard(it, overview) } }
                    if (session != null && recordingStartMs != null) {
                        session(session, recordingStartMs)
                    } else {
                        idle(device, overview, scan, paused, includePaused = true)
                    }
                    item("end") { Spacer(Modifier.size(Space.hair)) }
                }
            }
        }
    }
}

@Composable
private fun BatteryBadge(percent: Int) {
    val low = percent <= 20
    val label = stringResource(if (low) R.string.live_battery_low else R.string.live_battery, percent)
    Row(
        Modifier.padding(end = Space.xs).semantics(mergeDescendants = true) { contentDescription = label },
        verticalAlignment = Alignment.CenterVertically,
    ) {
        val tint = if (low) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.ok
        AppIcon(if (low) R.drawable.ic_battery_low else R.drawable.ic_battery_full, null, Modifier.size(Sizes.iconSmall), tint)
        Text(stringResource(R.string.percent, percent), style = MaterialTheme.typography.labelMedium)
    }
}

/**
 * 새 조각을 따라간다. 위로 올려 읽거나 새 문제를 보이는 중이면 그대로 두고, 맨 아래로 내리면 다시 따라간다.
 * 화면을 눕혀 목록이 짧아진 것은 올린 것으로 치지 않는다.
 */
@Composable
private fun FollowNewSegments(list: LazyListState, session: SessionSnapshot?, problem: SessionProblem?) {
    var following by remember(session == null) { mutableStateOf(true) }
    LaunchedEffect(list, session == null) {
        snapshotFlow { list.isScrollInProgress }.drop(1).filter { !it }.collect {
            val last = list.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0
            following = last >= list.layoutInfo.totalItemsCount - 3
        }
    }
    LaunchedEffect(problem) { if (problem != null) following = false }
    val count = session?.segments?.size ?: 0
    LaunchedEffect(count, session?.partial) {
        val last = list.layoutInfo.totalItemsCount - 1
        if (count > 0 && following && !list.isScrollInProgress && last >= 0) list.animateScrollToItem(last)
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
        R.drawable.ic_triangle_exclamation_point,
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
            failure?.kind == FailureKind.NOT_CONFIGURED ||
                failure?.kind == FailureKind.PERMANENT ||
                failure?.kind == FailureKind.BLOCKED_BY_POLICY ->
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
    val shortcuts = remember(gaps) { gapShortcuts(gaps) }
    NoticeCard(R.drawable.ic_triangle_exclamation_point, stringResource(title), detail = lines.joinToString("\n")) {
        for ((route, label) in shortcuts) {
            TextAction(label) { ui.go(route) }
        }
    }
}

@Composable
private fun EgressPolicyBadge(policy: EgressPolicy, onClick: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    Surface(
        onClick = onClick,
        modifier = Modifier.fillMaxWidth().heightIn(min = Sizes.touch),
        shape = CircleShape,
        color = scheme.secondaryContainer,
        contentColor = scheme.onSecondaryContainer,
    ) {
        Row(
            Modifier.padding(horizontal = Space.l, vertical = Space.s),
            horizontalArrangement = Arrangement.spacedBy(Space.s),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            AppIcon(R.drawable.ic_shield_check, null, Modifier.size(Sizes.iconSmall), scheme.onSecondaryContainer)
            Text(stringResource(policy.badgeLabel()), style = MaterialTheme.typography.labelLarge)
        }
    }
}

/** 밀린 녹음이 있을 때만 나온다. 옮기는 동안에는 같은 자리에 진행률을 보인다. */
@Composable
private fun BacklogCard(overview: DeviceOverview) {
    val ui = LocalUi.current
    val resources = LocalResources.current
    val transfer = overview.transfer
    val open = { ui.go(Routes.SD_CARD) }
    if (transfer is SdState.Syncing) {
        AppCard {
            Line(
                stringResource(R.string.sd_syncing, (transfer.progress * 100).toInt().coerceIn(0, 100)),
                transfer.secondsLeft?.let { stringResource(R.string.sd_time_left, resources.duration(it * 1000L)) },
                onClick = open,
            )
            LinearProgressIndicator({ transfer.progress }, Modifier.fillMaxWidth().padding(horizontal = Space.l).padding(bottom = Space.m))
        }
        return
    }
    val seconds = overview.backlogSeconds ?: return
    AppCard {
        Line(
            stringResource(R.string.storage_pending, resources.duration(seconds * 1000L)),
            onClick = open,
            trailing = { TextAction(R.string.sd_start) { ui.services.device.startSd() } },
        )
    }
}

@Composable
private fun StorageWarningCard(warning: StorageWarning, overview: DeviceOverview) {
    val ui = LocalUi.current
    when (warning) {
        StorageWarning.CLOCK -> NoticeCard(
            R.drawable.ic_triangle_exclamation_point,
            stringResource(R.string.storage_clock),
            detail = stringResource(R.string.storage_clock_hint),
        )
        StorageWarning.LOW_SPACE -> NoticeCard(
            R.drawable.ic_triangle_exclamation_point,
            stringResource(R.string.storage_low, LocalResources.current.duration((overview.storage?.freeSeconds?.toLong() ?: 0) * 1000)),
            detail = stringResource(R.string.storage_low_hint),
        ) { TextAction(R.string.sd_title) { ui.go(Routes.SD_CARD) } }
    }
}

// --- 쉬는 중 ------------------------------------------------------------------

private fun LazyListScope.idle(
    device: DeviceState,
    overview: DeviceOverview,
    scan: ScanState,
    paused: Boolean,
    includePaused: Boolean,
) {
    // 연결돼 있으면 위의 상태 카드와 아래 버튼이 같은 일을 한다.
    val off = paused && device.link != DeviceLink.CONNECTED && device.id.isNotEmpty()
    if (off && includePaused) item("paused") { PausedCard() }
    if (device.link != DeviceLink.CONNECTED && !off) {
        item("intro") {
            Column(Modifier.padding(vertical = Space.s), verticalArrangement = Arrangement.spacedBy(Space.xs)) {
                Text(stringResource(R.string.live_start_title), style = MaterialTheme.typography.titleLarge)
                Hint(stringResource(R.string.live_start_body))
            }
        }
    }
    item("omi_heading") { Heading(R.string.live_source_omi_section) }
    item("omi") { OmiCard(device, overview, scan) }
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
    item("source_divider") {
        Column {
            Spacer(Modifier.height(Space.s))
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            Spacer(Modifier.height(Space.xs))
            Heading(R.string.live_source_phone_section)
        }
    }
    item("phone") { PhoneMicCard() }
}

private val DeviceState.busy get() = link == DeviceLink.CONNECTING

@Composable
private fun OmiCard(device: DeviceState, overview: DeviceOverview, scan: ScanState) {
    val ui = LocalUi.current
    val controller = ui.services.device
    val scanNow = rememberPermission(Need.BLUETOOTH) { controller.startScan() }
    val reconnect = rememberPermission(
        Need.BLUETOOTH,
        rememberBatteryPrompt { controller.connect(device.id, device.name) },
    )
    AppCard {
        Column(Modifier.padding(Space.l), verticalArrangement = Arrangement.spacedBy(Space.s)) {
            Row(horizontalArrangement = Arrangement.spacedBy(Space.s), verticalAlignment = Alignment.CenterVertically) {
                AppIcon(R.drawable.ic_bluetooth, null, Modifier.size(Sizes.iconSmall), MaterialTheme.colorScheme.primary)
                Text(
                    device.name.ifBlank { stringResource(R.string.device_omi) },
                    style = MaterialTheme.typography.titleMedium,
                )
            }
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
            if (device.link != DeviceLink.CONNECTED) lastSeen(overview)?.let { Hint(it) }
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
            FlowRow(horizontalArrangement = Arrangement.spacedBy(Space.s)) {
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
private fun PausedCard() {
    val ui = LocalUi.current
    val turnOn = rememberPermission(Need.BLUETOOTH, rememberBatteryPrompt { ui.act.run { ui.services.session.switch(true) } })
    NoticeCard(R.drawable.ic_mic_off, stringResource(R.string.paused_title), detail = stringResource(R.string.paused_hint)) {
        TextAction(R.string.paused_turn_on, onClick = turnOn)
    }
}

@Composable
private fun PhoneMicCard() = AppCard {
    val start = rememberStartListening(Source.PHONE_MIC)
    Column(Modifier.padding(Space.l), verticalArrangement = Arrangement.spacedBy(Space.s)) {
        Row(horizontalArrangement = Arrangement.spacedBy(Space.s), verticalAlignment = Alignment.CenterVertically) {
            AppIcon(R.drawable.ic_smartphone, null, Modifier.size(Sizes.iconSmall), MaterialTheme.colorScheme.primary)
            Text(stringResource(R.string.source_phone), style = MaterialTheme.typography.titleMedium)
        }
        Hint(stringResource(R.string.live_phone_hint))
        SideButton(R.string.live_phone_start, onClick = start)
    }
}

// --- 듣는 중 ------------------------------------------------------------------

private fun LazyListScope.session(session: SessionSnapshot, startedAtMs: Long) {
    if (session.segments.isEmpty() && session.partial.isEmpty()) {
        item("waiting") {
            Column(
                Modifier.fillMaxWidth().padding(vertical = Space.xl),
                verticalArrangement = Arrangement.spacedBy(Space.m),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                HeroIcon(R.drawable.ic_audio_lines)
                Hint(stringResource(R.string.live_waiting))
            }
        }
        return
    }
    item("count") {
        val ui = LocalUi.current
        val resources = LocalResources.current
        val clipboard = LocalClipboard.current
        val scope = rememberCoroutineScope()
        FlowRow(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            itemVerticalAlignment = Alignment.CenterVertically,
        ) {
            Heading(R.string.live_current)
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Space.xs)) {
                Hint(stringResource(R.string.live_segments, session.segments.size))
                if (session.segments.isNotEmpty()) {
                    TextAction(R.string.live_copy_all) {
                        val content = TimeFormats.formatLiveTranscriptForCopy(
                            startedAtMs = startedAtMs,
                            segments = session.segments,
                            speakerLabel = { speakerId ->
                                resources.getString(R.string.speaker, speakerId.toInt() + 1)
                            },
                        )
                        scope.launch {
                            clipboard.setClipEntry(ClipData.newPlainText(session.conversationId, content).toClipEntry())
                            ui.act.show(R.string.conversation_copied)
                        }
                    }
                }
            }
        }
    }
    items(session.segments.size) { index ->
        val segment = session.segments[index]
        val timestamp = segmentTimestampMs(startedAtMs, segment)?.let {
            TimeFormats.formatSegmentTimestamp(it, startedAtMs)
        }
        SegmentRow(segment, timestamp = timestamp)
    }
    if (session.partial.isNotEmpty()) {
        item("partial") {
            val label = stringResource(R.string.live_partial, session.partial)
            Text(
                session.partial,
                Modifier.padding(start = Sizes.badge + Space.m).semantics { contentDescription = label },
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                fontStyle = FontStyle.Italic,
            )
        }
    }
}

/** 듣고 있는지, 무엇이 듣는지. 화면에서 가장 먼저 읽혀야 한다. */
@Composable
private fun StatusCard(session: SessionSnapshot?, paused: Boolean, startedAtMs: Long?) {
    val scheme = MaterialTheme.colorScheme
    val preparing = session?.state == State.STARTING || session?.state == State.STOPPING
    val (title, hint) = when {
        session == null && paused -> R.string.paused_title to R.string.paused_hint
        session == null -> R.string.live_idle to null
        session.state == State.STARTING -> R.string.live_starting to R.string.live_starting_hint
        session.state == State.STOPPING -> R.string.live_stopping to R.string.live_stopping_hint
        session.link == Link.DOWN -> R.string.live_down to R.string.live_down_hint
        session.link == Link.CONNECTING -> R.string.live_connecting to R.string.live_down_hint
        else -> R.string.live_listening to R.string.live_listening_hint
    }
    val offline = session != null && !preparing && session.link != Link.READY
    val live = session != null && !preparing && !offline
    val (container, content) = when {
        live -> scheme.primaryContainer to scheme.onPrimaryContainer
        offline -> scheme.warnContainer to scheme.onWarnContainer
        else -> scheme.surfaceContainerHigh to scheme.onSurface
    }
    AppCard(color = container) {
        Row(
            Modifier.padding(Space.l).semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite },
            horizontalArrangement = Arrangement.spacedBy(Space.l),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(Modifier.size(Sizes.touch), contentAlignment = Alignment.Center) {
                when {
                    preparing -> CircularProgressIndicator(Modifier.size(Sizes.iconLarge))
                    session == null -> AppIcon(R.drawable.ic_mic_off, null)
                    // 전사가 끊겨도 녹음은 이어지므로 녹음 표시는 그대로 둔다.
                    else -> RecordingBadge()
                }
            }
            Column(Modifier.weight(1f)) {
                Text(stringResource(title), color = content, style = MaterialTheme.typography.titleLarge)
                if (session != null) {
                    Row(horizontalArrangement = Arrangement.spacedBy(Space.xs), verticalAlignment = Alignment.CenterVertically) {
                        val source = if (session.source == Source.PHONE_MIC) R.drawable.ic_smartphone else R.drawable.ic_bluetooth
                        AppIcon(source, null, Modifier.size(Sizes.iconSmall), content)
                        Text(stringResource(session.source.label()), color = content, style = MaterialTheme.typography.titleSmall)
                    }
                    if (startedAtMs != null) {
                        Text(
                            stringResource(R.string.live_started_at, TimeFormats.formatStartDateTime(startedAtMs)),
                            color = content,
                            style = MaterialTheme.typography.bodyMedium.copy(fontFeatureSettings = "tnum"),
                        )
                    }
                }
                // 잘 듣고 있고 전사문이 나오면 자리를 전사문에 내준다.
                if (hint != null && (!live || session.segments.isEmpty())) Hint(stringResource(hint), color = content)
            }
        }
    }
}

/** 녹음 중이라는 표시. 시스템에서 애니메이션을 끄면 원만 남는다. */
@Composable
private fun RecordingBadge() {
    val color = MaterialTheme.colorScheme.recording
    val pulse by rememberInfiniteTransition().animateFloat(0f, 1f, infiniteRepeatable(tween(PULSE_MS)))
    Box(
        Modifier.fillMaxSize().drawBehind {
            drawCircle(color, size.minDimension / 2 * (0.8f + 0.4f * pulse), alpha = 0.4f * (1 - pulse))
            drawCircle(color, size.minDimension / 2 * 0.85f)
        },
        contentAlignment = Alignment.Center,
    ) { AppIcon(R.drawable.ic_mic, null, tint = MaterialTheme.colorScheme.onRecording) }
}

private const val PULSE_MS = 1_600

@Composable
fun SegmentRow(
    segment: Segment,
    timestamp: String? = null,
    displayText: String = segment.text,
    speakerName: String? = null,
    below: (@Composable () -> Unit)? = null,
    trailing: @Composable () -> Unit = {},
) = Row(
    Modifier.fillMaxWidth().padding(vertical = Space.xs),
    horizontalArrangement = Arrangement.spacedBy(Space.m),
) {
    val speaker = segment.speakerId.toInt() + 1
    val label = speakerName?.takeIf { it.isNotBlank() } ?: stringResource(R.string.speaker, speaker)
    Box(
        Modifier.size(Sizes.badge).background(SpeakerColors[segment.speakerId.mod(SpeakerColors.size)], CircleShape)
            .semantics(mergeDescendants = true) { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        // 배지는 장식이라 글자 크기를 따라 커지지 않는다. 이름은 설명이 읽어 준다.
        Text("$speaker", color = OnSpeaker, style = MaterialTheme.typography.labelMedium, maxLines = 1)
    }
    Column(Modifier.weight(1f).padding(top = if (timestamp == null && speakerName == null) Space.xs else Space.hair)) {
        if (timestamp != null || speakerName != null) {
            val header = listOfNotNull(timestamp, speakerName?.takeIf { it.isNotBlank() }).joinToString(" · ")
            Text(
                header,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                style = MaterialTheme.typography.bodyMedium.copy(fontFeatureSettings = "tnum"),
            )
        }
        Text(displayText)
        below?.invoke()
    }
    trailing()
}

@Composable
private fun Controls(session: SessionSnapshot?, paused: Boolean, horizontal: Boolean = false) {
    val ui = LocalUi.current
    val controller = ui.services.session
    if (session == null) {
        val start = rememberStartListening(Source.OMI)
        ControlBar(horizontal = horizontal, inPane = true) {
            BigButton(if (paused) R.string.paused_turn_on else R.string.live_start, it, stop = false, enabled = true, onClick = start)
        }
        return
    }
    val stopping = session.state == State.STOPPING
    ControlBar(horizontal = horizontal, inPane = true) {
        if (session.segments.isNotEmpty() || session.partial.isNotEmpty()) {
            SideButton(R.string.live_save_now, it.heightIn(min = Sizes.mainButton), !stopping) { controller.saveNow() }
        }
        BigButton(R.string.live_stop, it, stop = true, enabled = !stopping) { controller.stop() }
    }
}

/** 좁은 패널·세로 화면에서는 세로로 쌓고, 낮은 가로 화면에서는 나란히 놓아 높이를 지킨다. */
@Composable
private fun ControlBar(horizontal: Boolean = false, inPane: Boolean = false, content: @Composable (Modifier) -> Unit) {
    val padding = if (inPane) {
        Modifier.padding(vertical = Space.xs)
    } else {
        Modifier.padding(horizontal = Space.l, vertical = Space.m)
    }
    val gap = Arrangement.spacedBy(Space.s)
    if (horizontal) {
        Row(padding, gap) { content(Modifier.weight(1f)) }
    } else {
        Column(padding, gap) { content(Modifier.fillMaxWidth()) }
    }
}

@Composable
private fun BigButton(label: Int, modifier: Modifier, stop: Boolean, enabled: Boolean, onClick: () -> Unit) = Button(
    onClick,
    ButtonDefaults.shapes(),
    modifier.heightIn(min = Sizes.mainButton),
    enabled,
    MaterialTheme.colorScheme.run {
        if (stop) ButtonDefaults.buttonColors(recording, onRecording) else ButtonDefaults.buttonColors()
    },
) {
    AppIcon(if (stop) R.drawable.ic_circle_stop else R.drawable.ic_mic, null)
    Spacer(Modifier.width(Space.s))
    ButtonLabel(label)
}
