package org.libreomi.app.ui

import android.content.ClipData
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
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
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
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
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.platform.toClipEntry
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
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

private const val LIVE_RAIL_MIN_WIDTH_DP = 200f
private const val LIVE_RAIL_WIDE_THRESHOLD_DP = 780f
private const val LIVE_RAIL_COMPACT_THRESHOLD_DP = 660f
private const val LIVE_RAIL_WIDTH_RATIO = 0.42f
private const val LIVE_INLINE_ACTIONS_MIN_WIDTH_DP = 600f
private const val LIVE_INLINE_ACTIONS_MAX_FONT_SCALE = 1.3f
internal const val SOURCE_CHIPS_STACK_FONT_SCALE = 1.3f
internal const val SOURCE_CHIPS_MIN_ROW_WIDTH_DP = 360f

/** 글자 배율 1.3배 이상이거나 좁은 폭에서는 입력 소스 칩을 세로로 쌓아 낱말 중간 개행을 막는다. */
internal fun shouldStackSourceChips(availableWidthDp: Float, fontScale: Float): Boolean =
    fontScale >= SOURCE_CHIPS_STACK_FONT_SCALE ||
        availableWidthDp < SOURCE_CHIPS_MIN_ROW_WIDTH_DP * maxOf(fontScale, 1f)

/** `Expanded` 대형 태블릿에서는 300–320dp 고정 레일을 쓰고, 좁은 가로 화면에서는 전사문 폭을 보호한다. */
internal fun computeLiveRailWidthDp(availableWidthDp: Float): Float = when {
    availableWidthDp >= LIVE_RAIL_WIDE_THRESHOLD_DP -> Sizes.liveRail.value
    availableWidthDp >= LIVE_RAIL_COMPACT_THRESHOLD_DP -> Sizes.liveRailCompact.value
    else -> (availableWidthDp * LIVE_RAIL_WIDTH_RATIO).coerceIn(LIVE_RAIL_MIN_WIDTH_DP, Sizes.liveRailCompact.value)
}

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
    val connected = device.link == DeviceLink.CONNECTED
    val twoColumn = adaptive.useLiveTwoColumn(isListening = session != null)
    val tall = adaptive.heightClass != HeightClass.COMPACT
    val importAudio = rememberAudioImporter()

    // 대기 화면의 단일 시선 입력 소스 선택. Omi가 연결되면 Omi, 아니면 휴대폰 마이크를 기본으로 한다.
    var pickedSourceName by rememberSaveable { mutableStateOf<String?>(null) }
    val selectedSource = when (pickedSourceName) {
        Source.OMI.name -> Source.OMI
        Source.PHONE_MIC.name -> Source.PHONE_MIC
        else -> if (connected) Source.OMI else Source.PHONE_MIC
    }
    val startOmi = rememberStartListening(Source.OMI)
    val startPhone = rememberStartListening(Source.PHONE_MIC)
    val scanNow = rememberPermission(Need.BLUETOOTH) { ui.services.device.startScan() }
    val reconnect = rememberPermission(
        Need.BLUETOOTH,
        rememberBatteryPrompt { ui.services.device.connect(device.id, device.name) },
    )
    val copyTranscript = rememberTranscriptCopier(session, recordingStartMs)

    Screen(
        stringResource(R.string.app_name),
        canGoBack = false,
        actions = {
            device.battery?.let { BatteryBadge(it) }
            IconAction(R.drawable.ic_upload, R.string.import_audio_action, onClick = importAudio)
            IconAction(R.drawable.ic_message_circle, R.string.chat_title) { ui.go(Routes.CHAT) }
            IconAction(R.drawable.ic_shield_check, R.string.privacy_title) { ui.go(Routes.PRIVACY) }
        },
        // 대기에서는 중앙 집중 카드에 주 시작 버튼을 두고, 녹음 중에는 상단 바/좌측 레일에 제어 버튼을 고정한다.
        bottom = null,
        maxContentWidth = if (session == null) Sizes.liveContent else null,
    ) { padding ->
        val list = rememberLazyListState()
        FollowNewSegments(list, session, problem)
        // 목록은 위에 끼어든 카드를 가린 채 자리를 지킨다. 새 문제와 빠진 구성은 보여야 한다.
        LaunchedEffect(problem) { if (problem != null) list.scrollToItem(0) }
        // 듣기를 멈추면 목록이 바뀐다. 전사문의 끝에 머물면 첫 안내가 가려진다.
        LaunchedEffect(gaps.isNotEmpty(), session == null) { if (session == null) list.scrollToItem(0) }

        when {
            session == null -> {
                // 1단계: 대기 중 — 전 폼팩터 중앙 집중 단일 캔버스(최대 폭 680dp).
                LazyColumn(
                    Modifier
                        .padding(padding)
                        .fillMaxSize()
                        .padding(horizontal = Space.l),
                    list,
                    verticalArrangement = Arrangement.spacedBy(if (tall) Space.m else Space.s),
                ) {
                    item("top_spacer") { Spacer(Modifier.height(if (tall) Space.xs else Space.hair)) }
                    item("idle_focus") {
                        IdleFocusCard(
                            device = device,
                            scan = scan,
                            paused = paused,
                            compactHeight = !tall,
                            selectedSource = selectedSource,
                            onSelectSource = { pickedSourceName = it.name },
                            onStartOmi = startOmi,
                            onStartPhone = startPhone,
                            onConnect = reconnect,
                            onScan = scanNow,
                            onStopScan = { ui.services.device.stopScan() },
                        )
                    }
                    if (settings.egressPolicy != EgressPolicy.STANDARD) {
                        item("egress") { EgressPolicyBadge(settings.egressPolicy) { ui.go(Routes.PROCESSING) } }
                    }
                    problem?.let { item("problem") { ProblemCard(it) } }
                    // Omi가 연결된 대기 화면에서는 기기 설정 진입 카드가 스크롤 없이 보이도록 GapsCard보다 위에 둔다.
                    if (connected) {
                        item("omi_heading") { Heading(R.string.live_source_omi_section) }
                        item("omi") { OmiCard(device, overview, scan) }
                    }
                    if (connected && (overview.transfer is SdState.Syncing || overview.backlogSeconds != null)) {
                        item("backlog") { BacklogCard(overview) }
                    }
                    // 시작하지 못한 이유가 곧 빠진 구성이라 두 번 보이지 않는다.
                    if (gaps.isNotEmpty() && problem !is SessionProblem.Start) {
                        item("gaps") { GapsCard(gaps) }
                    }
                    overview.storageWarning?.let { item("storage") { StorageWarningCard(it, overview) } }
                    if (paused && !connected && device.id.isNotEmpty() && selectedSource != Source.OMI) {
                        item("paused") { PausedCard() }
                    }
                    idleReadiness(
                        device = device,
                        overview = overview,
                        scan = scan,
                        includeOmi = !connected,
                        onSelectPhoneMic = { pickedSourceName = Source.PHONE_MIC.name },
                    )
                    item("end") { Spacer(Modifier.size(Space.l)) }
                }
            }
            twoColumn -> {
                // 3단계: 녹음 중 + Expanded(≥840dp) 또는 HeightClass.COMPACT(눕힌 가로) — 좌측 제어 레일 + 우측 전사문 캔버스.
                BoxWithConstraints(
                    Modifier
                        .padding(padding)
                        .fillMaxSize()
                        .padding(horizontal = Space.l, vertical = if (tall) Space.s else Space.xs),
                ) {
                    val railWidth = computeLiveRailWidthDp(maxWidth.value).dp
                    Row(Modifier.fillMaxSize(), horizontalArrangement = Arrangement.spacedBy(Space.l)) {
                        Column(
                            Modifier.width(railWidth).fillMaxHeight(),
                            verticalArrangement = Arrangement.spacedBy(Space.s),
                        ) {
                            Column(
                                Modifier.weight(1f).verticalScroll(rememberScrollState()),
                                verticalArrangement = Arrangement.spacedBy(if (tall) Space.m else Space.s),
                            ) {
                                StatusCard(session, recordingStartMs)
                                if (settings.egressPolicy != EgressPolicy.STANDARD) {
                                    EgressPolicyBadge(settings.egressPolicy) { ui.go(Routes.PROCESSING) }
                                }
                                if (connected && (overview.transfer is SdState.Syncing || overview.backlogSeconds != null)) {
                                    BacklogCard(overview)
                                }
                                problem?.let { ProblemCard(it) }
                                if (gaps.isNotEmpty() && problem !is SessionProblem.Start) GapsCard(gaps)
                                overview.storageWarning?.let { StorageWarningCard(it, overview) }
                            }
                            Controls(session, horizontal = !tall)
                        }
                        LazyColumn(
                            Modifier.weight(1f).fillMaxHeight(),
                            list,
                            verticalArrangement = Arrangement.spacedBy(Space.m),
                        ) {
                            if (recordingStartMs != null) {
                                sessionItems(
                                    session = session,
                                    startedAtMs = recordingStartMs,
                                    showCopyAction = true,
                                    onCopyAll = copyTranscript,
                                )
                            }
                            item("end") { Spacer(Modifier.size(Space.l)) }
                        }
                    }
                }
            }
            else -> {
                // 2단계: 녹음 중 + Compact·Medium 세로(Fold 펼침 정사각형 ~700dp 포함) — 상단 고정 제어 바 + 하단 전체 폭 전사문.
                Column(
                    Modifier
                        .padding(padding)
                        .fillMaxSize()
                        .padding(start = Space.l, end = Space.l, top = Space.s),
                    verticalArrangement = Arrangement.spacedBy(Space.m),
                ) {
                    CompactListeningBar(
                        session = session,
                        startedAtMs = recordingStartMs,
                        onCopyAll = copyTranscript,
                    )
                    LazyColumn(
                        Modifier.weight(1f).fillMaxWidth(),
                        list,
                        verticalArrangement = Arrangement.spacedBy(Space.m),
                    ) {
                        if (settings.egressPolicy != EgressPolicy.STANDARD) {
                            item("egress") { EgressPolicyBadge(settings.egressPolicy) { ui.go(Routes.PROCESSING) } }
                        }
                        if (connected && (overview.transfer is SdState.Syncing || overview.backlogSeconds != null)) {
                            item("backlog") { BacklogCard(overview) }
                        }
                        problem?.let { item("problem") { ProblemCard(it) } }
                        if (gaps.isNotEmpty() && problem !is SessionProblem.Start) item("gaps") { GapsCard(gaps) }
                        overview.storageWarning?.let { item("storage") { StorageWarningCard(it, overview) } }
                        if (recordingStartMs != null) {
                            sessionItems(
                                session = session,
                                startedAtMs = recordingStartMs,
                                showCopyAction = false,
                                onCopyAll = copyTranscript,
                            )
                        }
                        item("end") { Spacer(Modifier.size(Space.l)) }
                    }
                }
            }
        }
    }
}

@Composable
private fun rememberTranscriptCopier(session: SessionSnapshot?, startedAtMs: Long?): () -> Unit {
    val ui = LocalUi.current
    val resources = LocalResources.current
    val clipboard = LocalClipboard.current
    val scope = rememberCoroutineScope()
    return {
        if (session != null && startedAtMs != null && session.segments.isNotEmpty()) {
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

// --- 대기: 단일 시선 캔버스 ---------------------------------------------------

@Composable
private fun IdleFocusCard(
    device: DeviceState,
    scan: ScanState,
    paused: Boolean,
    compactHeight: Boolean,
    selectedSource: Source,
    onSelectSource: (Source) -> Unit,
    onStartOmi: () -> Unit,
    onStartPhone: () -> Unit,
    onConnect: () -> Unit,
    onScan: () -> Unit,
    onStopScan: () -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val connected = device.link == DeviceLink.CONNECTED
    val showPaused = paused && selectedSource == Source.OMI && device.id.isNotEmpty()
    val titleRes = if (showPaused) R.string.paused_title else R.string.live_start_title
    val bodyRes = when {
        showPaused -> R.string.paused_hint
        selectedSource == Source.PHONE_MIC -> R.string.live_phone_hint
        else -> R.string.live_start_body
    }
    val padding = if (compactHeight) Space.m else Space.l
    val gap = if (compactHeight) Space.s else Space.m

    AppCard(color = scheme.surfaceContainer) {
        Column(
            Modifier.fillMaxWidth().padding(padding),
            verticalArrangement = Arrangement.spacedBy(gap),
        ) {
            Row(
                Modifier.fillMaxWidth().semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite },
                horizontalArrangement = Arrangement.spacedBy(Space.m),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(
                    Modifier.size(Sizes.touch).background(scheme.surfaceContainerHigh, CircleShape),
                    contentAlignment = Alignment.Center,
                ) {
                    AppIcon(R.drawable.ic_mic_off, null, tint = scheme.onSurface)
                }
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(Space.hair)) {
                    Text(stringResource(titleRes), style = MaterialTheme.typography.titleLarge)
                    Hint(stringResource(bodyRes))
                }
            }

            BoxWithConstraints(Modifier.fillMaxWidth()) {
                val stackSources = shouldStackSourceChips(maxWidth.value, LocalDensity.current.fontScale)
                if (stackSources) {
                    Column(
                        Modifier.fillMaxWidth().selectableGroup(),
                        verticalArrangement = Arrangement.spacedBy(Space.s),
                    ) {
                        SourceChip(
                            label = R.string.source_omi,
                            icon = R.drawable.ic_bluetooth,
                            selected = selectedSource == Source.OMI,
                            modifier = Modifier.fillMaxWidth(),
                            onClick = { onSelectSource(Source.OMI) },
                        )
                        SourceChip(
                            label = R.string.source_phone,
                            icon = R.drawable.ic_smartphone,
                            selected = selectedSource == Source.PHONE_MIC,
                            modifier = Modifier.fillMaxWidth(),
                            onClick = { onSelectSource(Source.PHONE_MIC) },
                        )
                    }
                } else {
                    Row(
                        Modifier.fillMaxWidth().selectableGroup(),
                        horizontalArrangement = Arrangement.spacedBy(Space.s),
                    ) {
                        SourceChip(
                            label = R.string.source_omi,
                            icon = R.drawable.ic_bluetooth,
                            selected = selectedSource == Source.OMI,
                            modifier = Modifier.weight(1f),
                            onClick = { onSelectSource(Source.OMI) },
                        )
                        SourceChip(
                            label = R.string.source_phone,
                            icon = R.drawable.ic_smartphone,
                            selected = selectedSource == Source.PHONE_MIC,
                            modifier = Modifier.weight(1f),
                            onClick = { onSelectSource(Source.PHONE_MIC) },
                        )
                    }
                }
            }

            // 한 화면의 주 동작은 하나다(docs/11-ui-guide.md §1.2).
            when {
                selectedSource == Source.PHONE_MIC ->
                    BigButton(R.string.live_phone_start, Modifier.fillMaxWidth(), stop = false, enabled = true, onClick = onStartPhone)
                connected ->
                    BigButton(
                        if (paused) R.string.paused_turn_on else R.string.live_start,
                        Modifier.fillMaxWidth(),
                        stop = false,
                        enabled = true,
                        onClick = onStartOmi,
                    )
                scan.running ->
                    BigButton(
                        R.string.device_scan_stop,
                        Modifier.fillMaxWidth(),
                        stop = false,
                        enabled = true,
                        icon = R.drawable.ic_bluetooth,
                        onClick = onStopScan,
                    )
                device.id.isNotEmpty() ->
                    BigButton(
                        R.string.device_connect,
                        Modifier.fillMaxWidth(),
                        stop = false,
                        enabled = !device.busy,
                        icon = R.drawable.ic_bluetooth,
                        onClick = onConnect,
                    )
                else ->
                    BigButton(
                        R.string.device_scan,
                        Modifier.fillMaxWidth(),
                        stop = false,
                        enabled = true,
                        icon = R.drawable.ic_bluetooth,
                        onClick = onScan,
                    )
            }
        }
    }
}

@Composable
private fun SourceChip(
    @StringRes label: Int,
    @DrawableRes icon: Int,
    selected: Boolean,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val container = if (selected) scheme.primaryContainer else scheme.surfaceContainerHigh
    val content = if (selected) scheme.onPrimaryContainer else scheme.onSurface
    Surface(
        modifier = modifier
            .heightIn(min = Sizes.touch)
            .selectable(selected = selected, role = Role.RadioButton, onClick = onClick),
        shape = CircleShape,
        color = container,
        contentColor = content,
    ) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = Space.m, vertical = Space.s),
            horizontalArrangement = Arrangement.spacedBy(Space.xs, Alignment.CenterHorizontally),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            AppIcon(icon, null, Modifier.size(Sizes.iconSmall), tint = content)
            Text(
                stringResource(label),
                style = MaterialTheme.typography.labelLarge,
                textAlign = TextAlign.Center,
                maxLines = 2,
                softWrap = true,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

private fun LazyListScope.idleReadiness(
    device: DeviceState,
    overview: DeviceOverview,
    scan: ScanState,
    includeOmi: Boolean,
    onSelectPhoneMic: () -> Unit,
) {
    if (includeOmi) {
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
    }
    item("source_divider") {
        Column {
            Spacer(Modifier.height(Space.xs))
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            Spacer(Modifier.height(Space.xs))
            Heading(R.string.live_source_phone_section)
        }
    }
    item("phone") { PhoneMicReadinessCard(onSelectPhoneMic) }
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
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(Space.s),
                verticalArrangement = Arrangement.spacedBy(Space.xs),
            ) {
                when (device.link) {
                    DeviceLink.CONNECTED -> {
                        SideButton(R.string.device_settings) { ui.go(Routes.DEVICE) }
                        SideButton(R.string.device_disconnect) { controller.disconnect() }
                    }
                    DeviceLink.CONNECTING, DeviceLink.RECONNECTING ->
                        SideButton(R.string.common_cancel) { controller.disconnect() }
                    DeviceLink.DISCONNECTED -> {
                        if (device.id.isNotEmpty()) SideButton(R.string.device_connect, onClick = reconnect)
                        if (scan.running) {
                            SideButton(R.string.device_scan_stop) { controller.stopScan() }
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
private fun PhoneMicReadinessCard(onSelectPhoneMic: () -> Unit) = AppCard {
    Row(
        Modifier
            .fillMaxWidth()
            .heightIn(min = Sizes.line)
            .clickable(role = Role.Button, onClick = onSelectPhoneMic)
            .padding(Space.l),
        horizontalArrangement = Arrangement.spacedBy(Space.m),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        AppIcon(R.drawable.ic_smartphone, null, Modifier.size(Sizes.iconSmall), MaterialTheme.colorScheme.primary)
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(Space.hair)) {
            Text(stringResource(R.string.source_phone), style = MaterialTheme.typography.titleMedium)
            Hint(stringResource(R.string.live_phone_hint))
        }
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
    val settings by ui.data.settings.collectAsStateWithLifecycle()
    val modelStates by ui.services.models.states.collectAsStateWithLifecycle()
    val lines = gaps.map { it.displayText(settings, ui.services.models.models, modelStates) }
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

// --- 듣는 중 ------------------------------------------------------------------

private fun LazyListScope.sessionItems(
    session: SessionSnapshot,
    startedAtMs: Long,
    showCopyAction: Boolean,
    onCopyAll: () -> Unit,
) {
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
        FlowRow(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            itemVerticalAlignment = Alignment.CenterVertically,
        ) {
            Heading(R.string.live_current)
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Space.xs)) {
                Hint(stringResource(R.string.live_segments, session.segments.size))
                if (showCopyAction && session.segments.isNotEmpty()) {
                    TextAction(R.string.live_copy_all, onClick = onCopyAll)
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

private data class ListeningStatusVisual(
    @param:StringRes val title: Int,
    @param:StringRes val hint: Int,
    val preparing: Boolean,
    val offline: Boolean,
    val live: Boolean,
)

private fun listeningStatusVisual(session: SessionSnapshot): ListeningStatusVisual {
    val preparing = session.state == State.STARTING || session.state == State.STOPPING
    val (title, hint) = when {
        session.state == State.STARTING -> R.string.live_starting to R.string.live_starting_hint
        session.state == State.STOPPING -> R.string.live_stopping to R.string.live_stopping_hint
        session.link == Link.DOWN -> R.string.live_down to R.string.live_down_hint
        session.link == Link.CONNECTING -> R.string.live_connecting to R.string.live_down_hint
        else -> R.string.live_listening to R.string.live_listening_hint
    }
    val offline = !preparing && session.link != Link.READY
    val live = !preparing && !offline
    return ListeningStatusVisual(title = title, hint = hint, preparing = preparing, offline = offline, live = live)
}

/**
 * 2단계(`Compact`·`Medium` 세로, Fold 펼침 정사각형 ~700dp 포함) 상단 컴팩트 고정 제어 바.
 * 상태·빨간 녹음 표시·시작 시각·전체 복사·저장·중지를 한곳에 고정해 전사문 전체 폭을 확보한다.
 */
@Composable
private fun CompactListeningBar(
    session: SessionSnapshot,
    startedAtMs: Long?,
    onCopyAll: () -> Unit,
) {
    val ui = LocalUi.current
    val controller = ui.services.session
    val scheme = MaterialTheme.colorScheme
    val visual = listeningStatusVisual(session)
    val stopping = session.state == State.STOPPING
    val hasText = session.segments.isNotEmpty() || session.partial.isNotEmpty()
    val (container, content) = when {
        visual.live -> scheme.primaryContainer to scheme.onPrimaryContainer
        visual.offline -> scheme.warnContainer to scheme.onWarnContainer
        else -> scheme.surfaceContainerHigh to scheme.onSurface
    }
    val fontScale = LocalDensity.current.fontScale

    AppCard(color = container) {
        BoxWithConstraints(Modifier.fillMaxWidth().padding(horizontal = Space.m, vertical = Space.s)) {
            val inlineActions = maxWidth.value >= LIVE_INLINE_ACTIONS_MIN_WIDTH_DP &&
                fontScale < LIVE_INLINE_ACTIONS_MAX_FONT_SCALE
            val statusBlock: @Composable (Modifier) -> Unit = { mod ->
                Row(
                    mod.semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite },
                    horizontalArrangement = Arrangement.spacedBy(Space.m),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Box(Modifier.size(Sizes.iconLarge), contentAlignment = Alignment.Center) {
                        if (visual.preparing) {
                            CircularProgressIndicator(Modifier.size(Sizes.icon))
                        } else {
                            RecordingBadge()
                        }
                    }
                    Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(Space.hair)) {
                        FlowRow(
                            horizontalArrangement = Arrangement.spacedBy(Space.s),
                            verticalArrangement = Arrangement.spacedBy(Space.hair),
                            itemVerticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                stringResource(visual.title),
                                color = content,
                                style = MaterialTheme.typography.titleMedium,
                            )
                            Row(
                                horizontalArrangement = Arrangement.spacedBy(Space.xs),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                val sourceIcon = if (session.source == Source.PHONE_MIC) R.drawable.ic_smartphone else R.drawable.ic_bluetooth
                                AppIcon(sourceIcon, null, Modifier.size(Sizes.iconSmall), content)
                                Text(stringResource(session.source.label()), color = content, style = MaterialTheme.typography.labelMedium)
                            }
                        }
                        if (startedAtMs != null) {
                            Text(
                                stringResource(R.string.live_started_at, TimeFormats.formatStartDateTime(startedAtMs)),
                                color = content,
                                style = MaterialTheme.typography.bodyMedium.copy(fontFeatureSettings = "tnum"),
                            )
                        }
                        if (!visual.live || session.segments.isEmpty()) {
                            Hint(stringResource(visual.hint), color = content)
                        }
                    }
                }
            }
            val actionsBlock: @Composable () -> Unit = {
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(Space.s),
                    verticalArrangement = Arrangement.spacedBy(Space.xs),
                    itemVerticalAlignment = Alignment.CenterVertically,
                ) {
                    if (session.segments.isNotEmpty()) {
                        TextButton(
                            onClick = onCopyAll,
                            modifier = Modifier.heightIn(min = Sizes.touch),
                            colors = ButtonDefaults.textButtonColors(contentColor = content),
                        ) {
                            AppIcon(R.drawable.ic_copy, null, Modifier.size(Sizes.iconSmall), tint = content)
                            Spacer(Modifier.width(Space.xs))
                            Text(stringResource(R.string.live_copy_all), textAlign = TextAlign.Center)
                        }
                    }
                    if (hasText) {
                        FilledTonalButton(
                            onClick = { controller.saveNow() },
                            shapes = ButtonDefaults.shapes(),
                            modifier = Modifier.heightIn(min = Sizes.touch),
                            enabled = !stopping,
                            colors = ButtonDefaults.filledTonalButtonColors(
                                containerColor = scheme.surfaceContainerLowest,
                                contentColor = scheme.onSurface,
                            ),
                        ) {
                            ButtonLabel(R.string.live_save_now)
                        }
                    }
                    Button(
                        onClick = { controller.stop() },
                        shapes = ButtonDefaults.shapes(),
                        modifier = Modifier.heightIn(min = Sizes.touch),
                        enabled = !stopping,
                        colors = ButtonDefaults.buttonColors(scheme.recording, scheme.onRecording),
                    ) {
                        AppIcon(R.drawable.ic_circle_stop, null, Modifier.size(Sizes.iconSmall))
                        Spacer(Modifier.width(Space.xs))
                        ButtonLabel(R.string.live_stop)
                    }
                }
            }

            if (inlineActions) {
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(Space.m),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    statusBlock(Modifier.weight(1f))
                    actionsBlock()
                }
            } else {
                Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(Space.xs)) {
                    statusBlock(Modifier.fillMaxWidth())
                    actionsBlock()
                }
            }
        }
    }
}

/** 듣고 있는지, 무엇이 듣는지. 화면에서 가장 먼저 읽혀야 한다. */
@Composable
private fun StatusCard(session: SessionSnapshot, startedAtMs: Long?) {
    val scheme = MaterialTheme.colorScheme
    val visual = listeningStatusVisual(session)
    val (container, content) = when {
        visual.live -> scheme.primaryContainer to scheme.onPrimaryContainer
        visual.offline -> scheme.warnContainer to scheme.onWarnContainer
        else -> scheme.surfaceContainerHigh to scheme.onSurface
    }
    AppCard(color = container) {
        Row(
            Modifier.padding(Space.l).semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite },
            horizontalArrangement = Arrangement.spacedBy(Space.l),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(Modifier.size(Sizes.touch), contentAlignment = Alignment.Center) {
                if (visual.preparing) {
                    CircularProgressIndicator(Modifier.size(Sizes.iconLarge))
                } else {
                    // 전사가 끊겨도 녹음은 이어지므로 녹음 표시는 그대로 둔다.
                    RecordingBadge()
                }
            }
            Column(Modifier.weight(1f)) {
                Text(stringResource(visual.title), color = content, style = MaterialTheme.typography.titleLarge)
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
                // 잘 듣고 있고 전사문이 나오면 자리를 전사문에 내준다.
                if (!visual.live || session.segments.isEmpty()) {
                    Hint(stringResource(visual.hint), color = content)
                }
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
    highlightedText: AnnotatedString? = null,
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
        if (highlightedText != null) Text(highlightedText) else Text(displayText)
        below?.invoke()
    }
    trailing()
}

@Composable
private fun Controls(session: SessionSnapshot, horizontal: Boolean = false) {
    val controller = LocalUi.current.services.session
    val stopping = session.state == State.STOPPING
    ControlBar(horizontal = horizontal) {
        if (session.segments.isNotEmpty() || session.partial.isNotEmpty()) {
            SideButton(R.string.live_save_now, it.heightIn(min = Sizes.mainButton), !stopping) { controller.saveNow() }
        }
        BigButton(R.string.live_stop, it, stop = true, enabled = !stopping) { controller.stop() }
    }
}

/** 좁은 패널·세로 화면에서는 세로로 쌓고, 낮은 가로 화면에서는 나란히 놓아 높이를 지킨다. */
@Composable
private fun ControlBar(horizontal: Boolean = false, content: @Composable (Modifier) -> Unit) {
    val padding = Modifier.padding(vertical = Space.xs)
    val gap = Arrangement.spacedBy(Space.s)
    if (horizontal) {
        Row(padding, gap) { content(Modifier.weight(1f)) }
    } else {
        Column(padding, gap) { content(Modifier.fillMaxWidth()) }
    }
}

@Composable
private fun BigButton(
    @StringRes label: Int,
    modifier: Modifier,
    stop: Boolean,
    enabled: Boolean,
    @DrawableRes icon: Int = if (stop) R.drawable.ic_circle_stop else R.drawable.ic_mic,
    onClick: () -> Unit,
) = Button(
    onClick,
    ButtonDefaults.shapes(),
    modifier.heightIn(min = Sizes.mainButton),
    enabled,
    MaterialTheme.colorScheme.run {
        if (stop) ButtonDefaults.buttonColors(recording, onRecording) else ButtonDefaults.buttonColors()
    },
) {
    AppIcon(icon, null)
    Spacer(Modifier.width(Space.s))
    ButtonLabel(label)
}
