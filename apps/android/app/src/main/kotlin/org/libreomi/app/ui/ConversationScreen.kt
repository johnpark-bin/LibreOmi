package org.libreomi.app.ui

import android.content.ClipData
import android.content.Context
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.MediaPlayer
import android.util.Log
import androidx.activity.compose.BackHandler
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.produceState
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.platform.toClipEntry
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.libreomi.app.R
import org.libreomi.app.inference.RediarizeOutcome
import org.libreomi.app.platform.AndroidLog
import uniffi.weft.Backend
import uniffi.weft.Conversation
import uniffi.weft.CopyPreset
import uniffi.weft.CorrectionSuggestion
import uniffi.weft.Job
import uniffi.weft.Marker
import uniffi.weft.MarkerKind
import uniffi.weft.RetainedAudioInfo
import uniffi.weft.Segment
import uniffi.weft.Source
import uniffi.weft.Topic

private data class ConversationDetail(
    val conversation: Conversation?,
    val jobs: List<Job>,
    val suggestions: List<CorrectionSuggestion>,
    val markers: List<Marker>,
    val audioInfo: RetainedAudioInfo?,
)

/** 제목이 비어 있거나 자동 요약이 꺼져 있으면 빠른 제목 입력 액션을 노출한다. */
internal fun shouldShowTitlePromptCta(conversation: Conversation, llmBackend: Backend): Boolean =
    conversation.title.isBlank() || llmBackend == Backend.DISABLED

/** 대화 분할이 가능한 경계 조각 인덱스 목록(두 번째 대화의 첫 조각). */
internal fun conversationSplitIndices(conversation: Conversation): List<Int> =
    if (conversation.segments.size >= 2) (1 until conversation.segments.size).toList() else emptyList()

/** 선택한 조각 인덱스 기준의 분할 벽시계 시각(ms). 범위 밖이면 null. */
internal fun computeConversationSplitAtMs(
    conversation: Conversation,
    splitIndex: Int = conversation.segments.size / 2,
): Long? {
    if (conversation.segments.size < 2 || splitIndex !in 1 until conversation.segments.size) return null
    val seg = conversation.segments[splitIndex]
    return segmentTimestampMs(conversation.createdAt, seg)
        ?: (conversation.createdAt + (seg.start * 1_000.0).toLong())
}

/** 검색 매칭 점프 시 항목이 상단 검색 바에 딱 붙지 않도록 안전한 음수 `scrollOffset`을 계산한다. */
internal fun computeSearchScrollOffsetPx(viewportHeightPx: Int, topMarginPx: Int): Int {
    if (viewportHeightPx <= 0 || topMarginPx <= 0) return 0
    return -minOf(topMarginPx, viewportHeightPx / 4)
}

/** 상세. 요약이 끝나거나 전사·마커·화자가 바뀌면 열어 둔 채로 갱신된다. */
@Composable
fun ConversationScreen(
    id: String,
    initialSearchQuery: String = "",
    onDeleted: (() -> Unit)? = null,
    onSplitCreated: ((String) -> Unit)? = null,
) {
    val ui = LocalUi.current
    val embedded = LocalEmbeddedPane.current
    val model = rememberLoad("conversation:$id") {
        ui.data.watch(Topic.CONVERSATIONS, Topic.JOBS) {
            // 작업을 먼저 읽는다. 거꾸로 하면 그사이 끝난 요약이 없는 것처럼 보일 수 있다.
            val jobs = jobs()
            val conv = conversation(id)
            val suggestions = if (conv != null) correctionSuggestions(id) else emptyList()
            val markers = if (conv != null) markersFor(id) else emptyList()
            val audioInfo = if (conv != null) retainedAudioInfo(id) else null
            ConversationDetail(conv, jobs.filter { it.target == id }, suggestions, markers, audioInfo)
        }
    }
    val detail = model.valueOrNull()
    val conversation = detail?.conversation
    val normalizedInitialQuery = remember(initialSearchQuery) { initialSearchQuery.trim() }
    var dialog by rememberSaveable(id) { mutableStateOf<String?>(null) }
    var focusTitleOnEdit by rememberSaveable(id) { mutableStateOf(false) }
    var menu by rememberSaveable(id) { mutableStateOf(false) }
    var searchOpen by rememberSaveable(id, normalizedInitialQuery) {
        mutableStateOf(normalizedInitialQuery.isNotEmpty())
    }
    var searchQuery by rememberSaveable(id, normalizedInitialQuery) {
        mutableStateOf(normalizedInitialQuery)
    }
    var focusSearchOnOpen by rememberSaveable(id, normalizedInitialQuery) { mutableStateOf(false) }
    var activeHitIndex by rememberSaveable(id, normalizedInitialQuery) { mutableIntStateOf(0) }
    var autoScrolledQuery by rememberSaveable(id, normalizedInitialQuery) { mutableStateOf("") }

    fun closeSearch() {
        searchOpen = false
        searchQuery = ""
        focusSearchOnOpen = false
        activeHitIndex = 0
        autoScrolledQuery = ""
    }
    BackHandler(searchOpen) { closeSearch() }

    Screen(
        stringResource(R.string.conversation_title),
        showTitle = !embedded,
        actions = {
            if (conversation != null) {
                IconAction(
                    R.drawable.ic_search,
                    R.string.conversation_search,
                    tint = if (searchOpen) MaterialTheme.colorScheme.primary else null,
                ) {
                    if (searchOpen) {
                        closeSearch()
                    } else {
                        searchOpen = true
                        focusSearchOnOpen = true
                    }
                }
                IconAction(R.drawable.ic_copy, R.string.conversation_copy_transcript) { dialog = "copy" }
                IconAction(R.drawable.ic_pencil, R.string.conversation_edit) {
                    focusTitleOnEdit = false
                    dialog = "edit"
                }
                IconAction(R.drawable.ic_ellipsis_vertical, R.string.common_more) { menu = true }
                DropdownMenu(menu, { menu = false }) {
                    DropdownMenuItem(
                        { Text(stringResource(R.string.marker_add)) },
                        {
                            menu = false
                            dialog = "marker_add"
                        },
                    )
                    DropdownMenuItem(
                        { Text(stringResource(R.string.speakers_manage)) },
                        {
                            menu = false
                            dialog = "speakers"
                        },
                    )
                    if (conversation.segments.size >= 2) {
                        DropdownMenuItem(
                            { Text(stringResource(R.string.conversation_split)) },
                            {
                                menu = false
                                dialog = "split"
                            },
                        )
                    }
                    DropdownMenuItem(
                        { Text(stringResource(R.string.conversation_pin_toggle)) },
                        {
                            menu = false
                            ui.act.run(R.string.conversation_pin_updated) {
                                ui.data.io {
                                    val next = !isConversationPinned(id)
                                    setConversationPinned(id, next)
                                }
                            }
                        },
                    )
                    DropdownMenuItem(
                        { Text(stringResource(R.string.conversation_reprocess)) },
                        {
                            menu = false
                            dialog = "reprocess"
                        },
                    )
                    DropdownMenuItem(
                        { Text(stringResource(R.string.common_delete), color = MaterialTheme.colorScheme.error) },
                        {
                            menu = false
                            dialog = "delete"
                        },
                    )
                }
            }
        },
    ) { padding ->
        // enableEdgeToEdge() 환경에서 Screen의 padding(하단 시스템 바)을 먼저 소비해 이중 하단 패딩을 막고 IME 높이만 더한다.
        Column(
            Modifier
                .fillMaxSize()
                .padding(padding)
                .consumeWindowInsets(padding)
                .imePadding(),
        ) {
            LoadContent(model) { loaded ->
                if (loaded.conversation == null) {
                    Placeholder(
                        R.drawable.ic_search_x,
                        stringResource(R.string.conversation_missing),
                        stringResource(R.string.conversation_missing_hint),
                    )
                } else {
                    key(loaded.conversation.id) {
                        Details(
                            loaded.conversation,
                            loaded.jobs,
                            loaded.suggestions,
                            loaded.markers,
                            loaded.audioInfo,
                            searchOpen = searchOpen,
                            searchQuery = searchQuery,
                            normalizedInitialQuery = normalizedInitialQuery,
                            focusSearchOnOpen = focusSearchOnOpen,
                            activeHitIndex = activeHitIndex,
                            autoScrolledQuery = autoScrolledQuery,
                            onSearchQueryChange = { next ->
                                searchQuery = next
                                activeHitIndex = 0
                                autoScrolledQuery = ""
                            },
                            onSearchFocused = { focusSearchOnOpen = false },
                            onCloseSearch = ::closeSearch,
                            onActiveHitIndexChange = { activeHitIndex = it },
                            onAutoScrolledQueryChange = { autoScrolledQuery = it },
                            onOpenSpeakers = { dialog = "speakers" },
                            onOpenAddMarker = { dialog = "marker_add" },
                            onOpenTitleEdit = {
                                focusTitleOnEdit = true
                                dialog = "edit"
                            },
                        )
                    }
                }
            }
        }
    }
    if (conversation == null) return
    val close = {
        dialog = null
        focusTitleOnEdit = false
    }
    when (dialog) {
        "copy" -> CopyTranscriptDialog(conversation, close)
        "edit" -> EditDialog(conversation, focusTitle = focusTitleOnEdit, onDismiss = close)
        "speakers" -> SpeakersDialog(conversation, close)
        "split" -> SplitConversationDialog(
            conversation = conversation,
            onDismiss = close,
            onSplit = { atMs ->
                ui.act.run {
                    val newId = ui.data.io { splitConversation(id, atMs) }
                    if (newId != null) {
                        ui.act.show(text(R.string.conversation_split_done), R.string.common_view) {
                            if (onSplitCreated != null) {
                                onSplitCreated(newId)
                            } else {
                                ui.go(Routes.conversation(newId))
                            }
                        }
                    } else {
                        ui.act.show(R.string.conversation_split_failed)
                    }
                }
            },
        )
        "marker_add" -> MarkerDialog(
            titleRes = R.string.marker_add,
            initialKind = MarkerKind.BOOKMARK,
            initialNote = "",
            onDismiss = close,
        ) { kind, note ->
            val atMs = conversation.createdAt + conversationDurationMs(conversation)
            ui.act.run(R.string.marker_saved) { ui.data.io { addMarker(conversation.id, atMs, kind, note) } }
        }
        "reprocess" -> ConfirmDialog(
            stringResource(R.string.conversation_reprocess),
            stringResource(R.string.conversation_reprocess_body),
            R.string.conversation_reprocess,
            danger = false,
            onDismiss = close,
        ) { ui.act.run(R.string.conversation_reprocess_started) { ui.data.io { reprocessConversation(id) } } }
        "delete" -> ConfirmDialog(
            stringResource(R.string.history_delete_title),
            stringResource(R.string.history_delete_one),
            R.string.common_delete,
            onDismiss = close,
        ) {
            ui.act.run(R.string.common_deleted) { ui.data.io { deleteConversation(id) } }
            if (onDeleted != null) onDeleted() else ui.back()
        }
    }
}

@Composable
private fun Details(
    conversation: Conversation,
    jobs: List<Job>,
    suggestions: List<CorrectionSuggestion>,
    markers: List<Marker>,
    audioInfo: RetainedAudioInfo?,
    searchOpen: Boolean,
    searchQuery: String,
    normalizedInitialQuery: String,
    focusSearchOnOpen: Boolean,
    activeHitIndex: Int,
    autoScrolledQuery: String,
    onSearchQueryChange: (String) -> Unit,
    onSearchFocused: () -> Unit,
    onCloseSearch: () -> Unit,
    onActiveHitIndexChange: (Int) -> Unit,
    onAutoScrolledQueryChange: (String) -> Unit,
    onOpenSpeakers: () -> Unit,
    onOpenAddMarker: () -> Unit,
    onOpenTitleEdit: () -> Unit,
) {
    val ui = LocalUi.current
    val context = LocalContext.current
    val audioManager = remember(context) {
        context.getSystemService(Context.AUDIO_SERVICE) as? AudioManager
    }
    val settings by ui.data.settings.collectAsStateWithLifecycle()
    val resources = LocalResources.current
    val durationMs = conversationDurationMs(conversation)
    val audioPath = audioInfo?.path
    val actualAudioDurationMs = remember(audioInfo, durationMs) {
        resolveAudioDurationMs(audioInfo, durationMs)
    }
    val firstSpeechMs = remember(audioInfo, conversation) {
        resolveFirstSpeechSeekMs(audioInfo, conversation)
    }
    val hasLongLeadingSilence = audioInfo != null && firstSpeechMs >= LONG_LEADING_SILENCE_MS
    var player by remember(audioPath) { mutableStateOf<MediaPlayer?>(null) }
    var focusRequest by remember(audioPath) { mutableStateOf<AudioFocusRequest?>(null) }
    var isPreparing by remember(audioPath) { mutableStateOf(false) }
    var isPlaying by remember(audioPath) { mutableStateOf(false) }
    var playingSegmentIndex by remember(audioPath) { mutableIntStateOf(-1) }
    var playingOffsetMs by remember(audioPath) { mutableLongStateOf(0L) }
    var playingSkippedSilence by remember(audioPath) { mutableStateOf(false) }
    var playGeneration by remember(audioPath) { mutableLongStateOf(0L) }
    fun stopAudio() {
        playGeneration += 1L
        val currentPlayer = player
        val currentFocus = focusRequest
        player = null
        focusRequest = null
        isPreparing = false
        isPlaying = false
        playingSegmentIndex = -1
        playingOffsetMs = 0L
        playingSkippedSilence = false
        releaseMediaPlayer(currentPlayer)
        if (currentFocus != null) {
            audioManager?.abandonAudioFocusRequest(currentFocus)
        }
    }
    DisposableEffect(audioPath) {
        onDispose {
            stopAudio()
        }
    }
    fun playFromMs(offsetMs: Long, segmentIdx: Int, skippedSilence: Boolean = false) {
        val path = audioPath ?: return
        stopAudio()
        val generation = playGeneration
        val attrs = AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_MEDIA)
            .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
            .build()
        val request = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT)
            .setAudioAttributes(attrs)
            .setOnAudioFocusChangeListener { change ->
                if (change == AudioManager.AUDIOFOCUS_LOSS || change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT) {
                    if (playGeneration == generation) stopAudio()
                }
            }
            .build()
        val focusResult = audioManager?.requestAudioFocus(request) ?: AudioManager.AUDIOFOCUS_REQUEST_GRANTED
        if (focusResult != AudioManager.AUDIOFOCUS_REQUEST_GRANTED) {
            Log.w(AndroidLog.TAG, "task=audio.focus result=denied code=$focusResult")
            ui.act.show(R.string.conversation_audio_play_failed)
            return
        }
        focusRequest = request
        isPreparing = true
        playingSegmentIndex = segmentIdx
        playingOffsetMs = offsetMs.coerceAtLeast(0L)
        playingSkippedSilence = skippedSilence
        try {
            val mp = MediaPlayer().apply {
                setAudioAttributes(attrs)
                setOnCompletionListener {
                    if (playGeneration == generation) stopAudio()
                }
                setOnErrorListener { _, what, extra ->
                    Log.w(AndroidLog.TAG, "task=audio.play result=failed ${formatMediaError(what, extra)}")
                    if (playGeneration == generation) {
                        stopAudio()
                        ui.act.show(R.string.conversation_audio_play_failed)
                    }
                    true
                }
                setOnPreparedListener { prepared ->
                    if (playGeneration != generation) {
                        releaseMediaPlayer(prepared)
                        return@setOnPreparedListener
                    }
                    try {
                        val targetMs = offsetMs.coerceAtLeast(0L)
                        if (targetMs > 50L && prepared.duration > 0) {
                            prepared.seekTo(targetMs.coerceAtMost(prepared.duration.toLong()).toInt())
                        }
                        prepared.start()
                        isPreparing = false
                        isPlaying = true
                    } catch (e: RuntimeException) {
                        Log.w(AndroidLog.TAG, "task=audio.start result=failed error=${e.javaClass.simpleName}")
                        stopAudio()
                        ui.act.show(R.string.conversation_audio_play_failed)
                    }
                }
                setDataSource(path)
                prepareAsync()
            }
            player = mp
        } catch (e: Exception) {
            Log.w(AndroidLog.TAG, "task=audio.prepare result=failed error=${e.javaClass.simpleName}")
            stopAudio()
            ui.act.show(R.string.conversation_audio_play_failed)
        }
    }
    var remembering by rememberSaveable { mutableStateOf<String?>(null) }
    var addingRuleFrom by rememberSaveable { mutableStateOf<String?>(null) }
    var showRawIndices by rememberSaveable(conversation.id) { mutableStateOf(IntArray(0)) }
    var editingSegmentIndex by rememberSaveable(conversation.id) { mutableStateOf<Int?>(null) }
    var addingMarkerAtMs by rememberSaveable(conversation.id) { mutableStateOf<Long?>(null) }
    var editingMarkerId by rememberSaveable(conversation.id) { mutableStateOf<Long?>(null) }
    var deletingMarkerId by rememberSaveable(conversation.id) { mutableStateOf<Long?>(null) }

    val timeline = remember(conversation.createdAt, conversation.segments, markers) {
        mergeConversationTimeline(conversation.createdAt, conversation.segments, markers)
    }
    val hasSpeakers = remember(conversation.segments, conversation.speakerNames) {
        conversationSpeakerIds(conversation).isNotEmpty()
    }
    val listState = rememberLazyListState()
    val scope = rememberCoroutineScope()
    val scheme = MaterialTheme.colorScheme
    val passiveHighlightStyle = remember(scheme.searchHighlight, scheme.onSearchHighlight) {
        SpanStyle(
            background = scheme.searchHighlight,
            color = scheme.onSearchHighlight,
            fontWeight = FontWeight.W600,
        )
    }
    val activeHighlightStyle = remember(scheme.searchActiveHighlight, scheme.onSearchActiveHighlight) {
        SpanStyle(
            background = scheme.searchActiveHighlight,
            color = scheme.onSearchActiveHighlight,
            fontWeight = FontWeight.W700,
        )
    }
    val showRawSet = remember(showRawIndices) { showRawIndices.toSet() }
    val searchItems = remember(conversation, jobs.size, suggestions.isNotEmpty(), timeline, showRawSet, resources) {
        buildConversationSearchItems(
            conversation = conversation,
            jobsCount = jobs.size,
            hasSuggestions = suggestions.isNotEmpty(),
            timeline = timeline,
            showRawIndices = showRawSet,
            markerText = { marker ->
                markerDisplayText(resources.getString(marker.kind.label()), marker.note)
            },
        )
    }
    val trimmedQuery = searchQuery.trim()
    val searchIndex by produceState(ConversationSearchIndex.EMPTY, trimmedQuery, searchItems, normalizedInitialQuery) {
        if (trimmedQuery.isEmpty()) {
            value = ConversationSearchIndex.EMPTY
            return@produceState
        }
        if (trimmedQuery != normalizedInitialQuery) delay(120L)
        value = withContext(Dispatchers.Default) {
            indexConversationMatches(trimmedQuery, searchItems)
        }
    }
    val indexReady = searchIndex.query == trimmedQuery
    val safeActiveHit = if (indexReady && searchIndex.hits.isNotEmpty()) {
        activeHitIndex.coerceIn(0, searchIndex.hits.lastIndex)
    } else {
        -1
    }
    val activeHit = if (indexReady) searchIndex.hits.getOrNull(safeActiveHit) else null
    val density = LocalDensity.current
    val searchScrollMarginPx = remember(density) { with(density) { Space.xl.roundToPx() } }
    suspend fun scrollToSearchHit(targetItem: Int) {
        val viewport = listState.layoutInfo.viewportEndOffset - listState.layoutInfo.viewportStartOffset
        val offset = computeSearchScrollOffsetPx(viewport, searchScrollMarginPx)
        listState.animateScrollToItem(targetItem, offset)
    }
    LaunchedEffect(searchIndex, trimmedQuery, autoScrolledQuery) {
        if (trimmedQuery.isNotEmpty() && searchIndex.query == trimmedQuery && searchIndex.hits.isNotEmpty() && autoScrolledQuery != trimmedQuery) {
            onActiveHitIndexChange(0)
            onAutoScrolledQueryChange(trimmedQuery)
            scrollToSearchHit(searchIndex.hits.first().listItemIndex)
        }
    }
    fun jumpMatch(step: Int) {
        if (!indexReady || searchIndex.hits.isEmpty()) return
        val next = nextSearchHitIndex(safeActiveHit, searchIndex.hits.size, step)
        if (next >= 0) {
            onActiveHitIndexChange(next)
            val targetItem = searchIndex.hits[next].listItemIndex
            scope.launch { scrollToSearchHit(targetItem) }
        }
    }

    Column(Modifier.fillMaxSize()) {
        if (searchOpen) {
            ConversationSearchBar(
                query = searchQuery,
                activeIndex = safeActiveHit,
                totalCount = if (indexReady) searchIndex.totalCount else 0,
                showZeroState = indexReady && trimmedQuery.isNotEmpty() && searchIndex.totalCount == 0,
                focusOnOpen = focusSearchOnOpen,
                onFocused = onSearchFocused,
                onQueryChange = onSearchQueryChange,
                onPrev = { jumpMatch(-1) },
                onNext = { jumpMatch(1) },
                onClose = onCloseSearch,
            )
        }
        LazyColumn(
            Modifier.weight(1f).fillMaxWidth(),
            state = listState,
            contentPadding = PaddingValues(Space.l),
            verticalArrangement = Arrangement.spacedBy(Space.s),
        ) {
        item("header") {
            Column(verticalArrangement = Arrangement.spacedBy(Space.xs)) {
                val titleText = conversation.title.ifBlank { stringResource(R.string.untitled) }
                val titleRanges = if (indexReady && conversation.title.isNotEmpty()) {
                    searchIndex.fieldsByKey["header"].orEmpty()
                } else {
                    emptyList()
                }
                if (titleRanges.isNotEmpty()) {
                    val activeTitleMatch = activeHit?.takeIf { it.itemKey == "header" }?.matchIndexInField
                    Text(
                        buildHighlightedText(
                            text = titleText,
                            ranges = titleRanges,
                            highlightStyle = passiveHighlightStyle,
                            activeMatchIndex = activeTitleMatch,
                            activeHighlightStyle = activeHighlightStyle,
                        ),
                        Modifier.semantics { heading() },
                        style = MaterialTheme.typography.headlineSmall,
                    )
                } else {
                    Text(
                        titleText,
                        Modifier.semantics { heading() },
                        style = MaterialTheme.typography.headlineSmall,
                    )
                }
                if (shouldShowTitlePromptCta(conversation, settings.llm)) {
                    FilledTonalButton(
                        onClick = onOpenTitleEdit,
                        shapes = ButtonDefaults.shapes(),
                        modifier = Modifier.padding(top = Space.xs).heightIn(min = Sizes.touch),
                    ) {
                        AppIcon(R.drawable.ic_pencil, null, Modifier.size(Sizes.iconSmall))
                        Spacer(Modifier.width(Space.s))
                        ButtonLabel(
                            if (conversation.title.isBlank()) R.string.conversation_add_title else R.string.conversation_edit,
                        )
                    }
                }
                val at = TimeFormats.formatConversationHeaderRange(conversation.createdAt, durationMs)
                val estimated = conversation.source == Source.SDCARD
                Text(
                    if (estimated) stringResource(R.string.date_estimated, at) else at,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    style = MaterialTheme.typography.bodyMedium.copy(fontFeatureSettings = "tnum"),
                )
                if (estimated) Hint(stringResource(R.string.conversation_time_estimated))
                Hint(
                    listOfNotNull(
                        TimeFormats.formatDurationCompact(durationMs),
                        conversation.source?.let { stringResource(it.label()) },
                    ).joinToString(" · "),
                )
                val stt = conversation.sttBackend?.let { stringResource(R.string.conversation_stt, stringResource(it.label())) }
                val llm = conversation.llmBackend?.let { stringResource(R.string.conversation_llm, stringResource(it.label())) }
                Hint(listOfNotNull(stt, llm).joinToString(" · "))
            }
        }
        item("audio_bar") {
            if (audioPath != null) {
                val activePlayback = isPlaying || isPreparing
                Column(
                    Modifier
                        .fillMaxWidth()
                        .background(MaterialTheme.colorScheme.surfaceContainer, MaterialTheme.shapes.medium)
                        .padding(horizontal = Space.m, vertical = Space.s),
                    verticalArrangement = Arrangement.spacedBy(Space.xs),
                ) {
                    Row(
                        Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(Space.s),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        IconAction(
                            if (activePlayback) R.drawable.ic_circle_stop else R.drawable.ic_audio_lines,
                            if (activePlayback) R.string.conversation_audio_stop else R.string.conversation_audio_play,
                        ) {
                            if (activePlayback) {
                                stopAudio()
                            } else {
                                val plan = planFullAudioPlayback(audioInfo, conversation)
                                playFromMs(plan.seekMs, -1, skippedSilence = plan.skippedLeadingSilence)
                            }
                        }
                        val statusText = when {
                            isPreparing -> stringResource(R.string.conversation_audio_preparing)
                            isPlaying && playingSegmentIndex >= 0 ->
                                stringResource(R.string.conversation_audio_playing_from, resources.duration(playingOffsetMs))
                            isPlaying && playingSkippedSilence ->
                                stringResource(R.string.conversation_audio_playing_skipped, resources.duration(playingOffsetMs))
                            isPlaying -> stringResource(R.string.conversation_audio_playing, resources.duration(actualAudioDurationMs))
                            else -> stringResource(R.string.conversation_audio_label, resources.duration(actualAudioDurationMs))
                        }
                        Text(
                            statusText,
                            Modifier.weight(1f),
                            style = MaterialTheme.typography.bodyMedium,
                            color = if (activePlayback) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        TextAction(R.string.conversation_audio_delete) {
                            stopAudio()
                            ui.act.run(R.string.conversation_audio_deleted) {
                                ui.data.io { deleteRetainedAudio(conversation.id) }
                            }
                        }
                    }
                    if (hasLongLeadingSilence) {
                        FlowRow(
                            Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(Space.s),
                            itemVerticalAlignment = Alignment.CenterVertically,
                        ) {
                            Hint(stringResource(R.string.conversation_audio_leading_silence, resources.duration(firstSpeechMs)))
                            TextAction(R.string.conversation_audio_from_start) {
                                playFromMs(0L, -1, skippedSilence = false)
                            }
                            TextButton(
                                onClick = { playFromMs(firstSpeechMs, -1, skippedSilence = true) },
                                modifier = Modifier.heightIn(min = Sizes.touch),
                            ) {
                                Text(stringResource(R.string.conversation_audio_skip_silence, resources.duration(firstSpeechMs)))
                            }
                        }
                    }
                }
            } else {
                NoticeCard(
                    icon = R.drawable.ic_info,
                    text = stringResource(R.string.conversation_audio_missing),
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                ) {
                    TextAction(R.string.conversation_audio_retention_settings) { ui.go(Routes.PROCESSING) }
                }
            }
        }
        items(jobs.size) { JobNotice(jobs[it]) }
        if (conversation.fragment) item("fragment") { FragmentNotice(conversation.id) }
        item("summary_heading") { Heading(R.string.conversation_summary) }
        item("summary") {
            if (conversation.summary.isBlank()) {
                val hintRes = if (settings.llm == Backend.DISABLED) {
                    R.string.conversation_no_summary_disabled
                } else {
                    R.string.conversation_no_summary
                }
                Hint(stringResource(hintRes))
            } else {
                val summaryRanges = if (indexReady) searchIndex.fieldsByKey["summary"].orEmpty() else emptyList()
                val activeSummaryMatch = activeHit?.takeIf { it.itemKey == "summary" }?.matchIndexInField
                SelectionContainer {
                    if (summaryRanges.isNotEmpty()) {
                        Text(
                            buildHighlightedText(
                                text = conversation.summary,
                                ranges = summaryRanges,
                                highlightStyle = passiveHighlightStyle,
                                activeMatchIndex = activeSummaryMatch,
                                activeHighlightStyle = activeHighlightStyle,
                            ),
                        )
                    } else {
                        Text(conversation.summary)
                    }
                }
            }
        }
        if (suggestions.isNotEmpty()) {
            item("corrections") { CorrectionSuggestionsCard(conversation.id, suggestions) }
        }
        item("transcript_heading") {
            val diarizingId by ui.services.diarizingConversationId.collectAsStateWithLifecycle()
            val canRediarize = ui.services.rediarizeConversation != null &&
                audioPath?.endsWith(".wav", ignoreCase = true) == true &&
                conversation.segments.any { !it.isUser && it.startAt != null && it.endAt != null }
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Heading(R.string.conversation_transcript)
                Row(verticalAlignment = Alignment.CenterVertically) {
                    if (canRediarize) {
                        val isThisRunning = diarizingId == conversation.id
                        if (isThisRunning) {
                            val loadingLabel = stringResource(R.string.speakers_rediarize_running)
                            Box(
                                Modifier
                                    .size(Sizes.touch)
                                    .semantics { contentDescription = loadingLabel },
                                contentAlignment = Alignment.Center,
                            ) {
                                CircularProgressIndicator(Modifier.size(Sizes.iconSmall), strokeWidth = 2.dp)
                            }
                        } else {
                            IconAction(R.drawable.ic_refresh_cw, R.string.speakers_rediarize) {
                                val runner = ui.services.rediarizeConversation
                                if (diarizingId != null) {
                                    ui.act.show(
                                        if (diarizingId == conversation.id) {
                                            R.string.speakers_rediarize_busy_self
                                        } else {
                                            R.string.speakers_rediarize_busy_other
                                        },
                                    )
                                    return@IconAction
                                }
                                val targetId = conversation.id
                                // 화면을 벗어나도 결과 스낵바가 유실되지 않도록 Act(ViewModel) 범위에서 실행한다.
                                ui.act.run {
                                    when (val outcome = runner(targetId)) {
                                        is RediarizeOutcome.Done -> ui.act.show(
                                            text(
                                                R.string.speakers_rediarize_done,
                                                outcome.speakerCount,
                                                outcome.changedSegments,
                                            ),
                                        )
                                        RediarizeOutcome.Disabled -> ui.act.show(R.string.speakers_rediarize_disabled)
                                        RediarizeOutcome.NotInstalled -> ui.act.show(R.string.speakers_rediarize_missing)
                                        is RediarizeOutcome.UnsupportedAudio -> ui.act.show(
                                            when (outcome.reason) {
                                                "audio file too large" -> text(R.string.speakers_rediarize_too_large)
                                                "no absolute timestamps" -> text(R.string.speakers_rediarize_no_timestamps)
                                                else -> text(R.string.speakers_rediarize_unsupported)
                                            },
                                        )
                                        RediarizeOutcome.EmptyAudio -> ui.act.show(R.string.speakers_rediarize_empty)
                                        RediarizeOutcome.Busy -> ui.act.show(
                                            if (ui.services.diarizingConversationId.value == targetId) {
                                                R.string.speakers_rediarize_busy_self
                                            } else {
                                                R.string.speakers_rediarize_busy_other
                                            },
                                        )
                                        is RediarizeOutcome.Failed -> ui.act.show(
                                            text(R.string.speakers_rediarize_failed, outcome.reason),
                                        )
                                    }
                                }
                            }
                        }
                    }
                    if (hasSpeakers) {
                        IconAction(R.drawable.ic_users, R.string.speakers_manage, onClick = onOpenSpeakers)
                    }
                    IconAction(R.drawable.ic_flag, R.string.marker_add, onClick = onOpenAddMarker)
                }
            }
        }
        if (timeline.isEmpty()) item { Hint(stringResource(R.string.conversation_no_transcript)) }
        items(
            timeline,
            key = { item ->
                when (item) {
                    is ConversationTimelineItem.SegmentItem -> "seg_${item.index}"
                    is ConversationTimelineItem.MarkerItem -> "mrk_${item.marker.id}"
                }
            },
        ) { item ->
            when (item) {
                is ConversationTimelineItem.MarkerItem -> {
                    val itemKey = "mrk_${item.marker.id}"
                    val kindLabel = stringResource(item.marker.kind.label())
                    val markerText = markerDisplayText(kindLabel, item.marker.note)
                    val markerRanges = if (indexReady) searchIndex.fieldsByKey[itemKey].orEmpty() else emptyList()
                    val activeMarkerMatch = activeHit?.takeIf { it.itemKey == itemKey }?.matchIndexInField
                    val highlighted = if (markerRanges.isNotEmpty()) {
                        buildHighlightedText(
                            text = markerText,
                            ranges = markerRanges,
                            highlightStyle = passiveHighlightStyle,
                            activeMatchIndex = activeMarkerMatch,
                            activeHighlightStyle = activeHighlightStyle,
                        )
                    } else {
                        null
                    }
                    MarkerRow(
                        marker = item.marker,
                        timestamp = TimeFormats.formatSegmentTimestamp(item.marker.atMs, conversation.createdAt),
                        highlightedText = highlighted,
                        onEdit = { editingMarkerId = item.marker.id },
                        onDelete = { deletingMarkerId = item.marker.id },
                    )
                }
                is ConversationTimelineItem.SegmentItem -> {
                    val index = item.index
                    val segment = item.segment
                    val itemKey = "seg_$index"
                    val timestamp = item.atMs?.let { TimeFormats.formatSegmentTimestamp(it, conversation.createdAt) }
                    val speakerLabel = resolveSpeakerName(segment.speakerId, conversation.speakerNames) {
                        resources.getString(R.string.speaker, it)
                    }
                    val rawText = segment.rawText
                    val showRaw = rawText != null && index in showRawIndices
                    val displayText = if (showRaw) rawText else segment.text
                    val segRanges = if (indexReady) searchIndex.fieldsByKey[itemKey].orEmpty() else emptyList()
                    val activeSegMatch = activeHit?.takeIf { it.itemKey == itemKey }?.matchIndexInField
                    val highlighted = if (segRanges.isNotEmpty()) {
                        buildHighlightedText(
                            text = displayText,
                            ranges = segRanges,
                            highlightStyle = passiveHighlightStyle,
                            activeMatchIndex = activeSegMatch,
                            activeHighlightStyle = activeHighlightStyle,
                        )
                    } else {
                        null
                    }
                    SelectionContainer {
                        SegmentRow(
                            segment,
                            timestamp = timestamp,
                            displayText = displayText,
                            highlightedText = highlighted,
                            speakerName = speakerLabel,
                            below = {
                                if (showRaw) {
                                    Hint(
                                        stringResource(R.string.conversation_showing_raw),
                                        Modifier.padding(top = Space.hair),
                                    )
                                } else if (segment.userEdited) {
                                    Hint(
                                        stringResource(R.string.segment_user_edited),
                                        Modifier.padding(top = Space.hair),
                                    )
                                }
                                FlowRow(
                                    Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.spacedBy(Space.xs),
                                    itemVerticalAlignment = Alignment.CenterVertically,
                                ) {
                                    if (audioPath != null) {
                                        val seekMs = resolveAnchorStreamMs(
                                            item.atMs ?: conversation.createdAt,
                                            audioInfo,
                                            conversation.createdAt,
                                        )
                                        val seekLabel = resources.duration(seekMs)
                                        FilterChip(
                                            selected = (isPlaying || isPreparing) && playingSegmentIndex == index,
                                            onClick = {
                                                if ((isPlaying || isPreparing) && playingSegmentIndex == index) {
                                                    stopAudio()
                                                } else {
                                                    playFromMs(seekMs, index)
                                                }
                                            },
                                            label = { Text(stringResource(R.string.conversation_audio_seek, seekLabel)) },
                                        )
                                    }
                                    if (rawText != null) {
                                        TextAction(
                                            if (showRaw) R.string.conversation_show_corrected else R.string.conversation_show_raw,
                                        ) {
                                            showRawIndices = if (showRaw) {
                                                showRawIndices.filterNot { it == index }.toIntArray()
                                            } else {
                                                showRawIndices + index
                                            }
                                        }
                                    }
                                    IconAction(R.drawable.ic_pencil, R.string.segment_edit) { editingSegmentIndex = index }
                                    IconAction(R.drawable.ic_flag, R.string.marker_add) {
                                        addingMarkerAtMs = item.atMs ?: conversation.createdAt
                                    }
                                    IconAction(R.drawable.ic_arrow_left_right, R.string.replacements_add_from_segment) {
                                        addingRuleFrom = rawText ?: segment.text
                                    }
                                    IconAction(R.drawable.ic_bookmark_plus, R.string.conversation_remember) {
                                        remembering = segment.text
                                    }
                                }
                            },
                        )
                    }
                }
            }
        }
        }
    }

    remembering?.let { text ->
        MemoryDialog(R.string.conversation_remember, text, { remembering = null }) { content ->
            saveMemory(null, content, conversation.id)
        }
    }
    addingRuleFrom?.let { initial ->
        ReplacementRuleDialog(
            title = R.string.replacements_add,
            rules = settings.replacements,
            initialFrom = initial,
            onDismiss = { addingRuleFrom = null },
            onSave = { from, to, ignoreCase ->
                ui.act.run {
                    ui.data.updateSettings { copy(replacements = addReplacementRule(replacements, from, to, ignoreCase)) }
                    val updated = ui.data.io { applyReplacementsToConversation(conversation.id) }
                    ui.act.show(
                        if (updated > 0u) {
                            text(R.string.replacements_saved_updated, updated.toInt())
                        } else {
                            text(R.string.replacements_saved_none)
                        },
                    )
                }
            },
        )
    }
    editingSegmentIndex?.let { index ->
        val segment = conversation.segments.getOrNull(index)
        if (segment != null) {
            EditSegmentDialog(
                segment = segment,
                onDismiss = { editingSegmentIndex = null },
                onSave = { newText ->
                    ui.act.run(R.string.common_saved) {
                        ui.data.io { editSegmentText(conversation.id, index.toUInt(), newText) }
                    }
                },
                onRestoreRaw = {
                    ui.act.run(R.string.segment_restored) {
                        ui.data.io { restoreSegmentRawText(conversation.id, index.toUInt()) }
                    }
                },
            )
        }
    }
    addingMarkerAtMs?.let { atMs ->
        MarkerDialog(
            titleRes = R.string.marker_add,
            initialKind = MarkerKind.BOOKMARK,
            initialNote = "",
            onDismiss = { addingMarkerAtMs = null },
        ) { kind, note ->
            ui.act.run(R.string.marker_saved) {
                ui.data.io { addMarker(conversation.id, atMs, kind, note) }
            }
        }
    }
    editingMarkerId?.let { id ->
        val marker = markers.firstOrNull { it.id == id }
        if (marker != null) {
            MarkerDialog(
                titleRes = R.string.marker_edit,
                initialKind = marker.kind,
                initialNote = marker.note,
                onDismiss = { editingMarkerId = null },
            ) { kind, note ->
                ui.act.run(R.string.marker_saved) {
                    ui.data.io { updateMarker(marker.id, kind, note) }
                }
            }
        }
    }
    deletingMarkerId?.let { id ->
        ConfirmDialog(
            stringResource(R.string.marker_delete_title),
            stringResource(R.string.marker_delete_body),
            R.string.common_delete,
            onDismiss = { deletingMarkerId = null },
        ) {
            ui.act.run(R.string.common_deleted) { ui.data.io { deleteMarker(id) } }
        }
    }
}

@Composable
private fun ConversationSearchBar(
    query: String,
    activeIndex: Int,
    totalCount: Int,
    showZeroState: Boolean,
    focusOnOpen: Boolean,
    onFocused: () -> Unit,
    onQueryChange: (String) -> Unit,
    onPrev: () -> Unit,
    onNext: () -> Unit,
    onClose: () -> Unit,
) {
    val focusRequester = remember { FocusRequester() }
    LaunchedEffect(focusOnOpen) {
        if (focusOnOpen) {
            try {
                focusRequester.requestFocus()
            } catch (_: IllegalStateException) {
                // 입력란 연결 직전 타이밍에는 포커스 요청을 건너뛴다.
            }
            onFocused()
        }
    }
    Column(
        Modifier
            .fillMaxWidth()
            .background(MaterialTheme.colorScheme.surfaceContainerLow)
            .padding(horizontal = Space.l, vertical = Space.s),
        verticalArrangement = Arrangement.spacedBy(Space.xs),
    ) {
        OutlinedTextField(
            value = query,
            onValueChange = onQueryChange,
            modifier = Modifier.fillMaxWidth().focusRequester(focusRequester),
            label = { Text(stringResource(R.string.conversation_search_hint)) },
            leadingIcon = { AppIcon(R.drawable.ic_search, null) },
            trailingIcon = { IconAction(R.drawable.ic_x, R.string.conversation_search_close, onClick = onClose) },
            singleLine = true,
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
            keyboardActions = KeyboardActions(onSearch = { onNext() }),
        )
        if (query.isNotBlank()) {
            val shownIndex = if (totalCount > 0 && activeIndex >= 0) activeIndex + 1 else 0
            Row(
                Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(Space.s),
            ) {
                Column(Modifier.weight(1f)) {
                    Text(
                        stringResource(R.string.conversation_search_count, shownIndex, totalCount),
                        style = MaterialTheme.typography.bodyMedium.copy(fontFeatureSettings = "tnum"),
                        color = if (totalCount > 0) {
                            MaterialTheme.colorScheme.onSurface
                        } else {
                            MaterialTheme.colorScheme.onSurfaceVariant
                        },
                    )
                    if (showZeroState) {
                        Hint(stringResource(R.string.conversation_search_empty))
                    }
                }
                IconAction(
                    R.drawable.ic_chevron_up,
                    R.string.conversation_search_prev,
                    enabled = totalCount > 1,
                    onClick = onPrev,
                )
                IconAction(
                    R.drawable.ic_chevron_down,
                    R.string.conversation_search_next,
                    enabled = totalCount > 1,
                    onClick = onNext,
                )
            }
        }
    }
}

@Composable
private fun MarkerRow(
    marker: Marker,
    timestamp: String,
    highlightedText: AnnotatedString? = null,
    onEdit: () -> Unit,
    onDelete: () -> Unit,
) {
    val kindLabel = stringResource(marker.kind.label())
    AppCard(color = MaterialTheme.colorScheme.secondaryContainer) {
        Row(
            Modifier.fillMaxWidth().padding(start = Space.l, top = Space.s, bottom = Space.s, end = Space.xs),
            horizontalArrangement = Arrangement.spacedBy(Space.m),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            AppIcon(marker.kind.icon(), null, tint = MaterialTheme.colorScheme.onSecondaryContainer)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(Space.hair)) {
                Text(
                    timestamp,
                    color = MaterialTheme.colorScheme.onSecondaryContainer,
                    style = MaterialTheme.typography.bodyMedium.copy(fontFeatureSettings = "tnum"),
                )
                val markerText = markerDisplayText(kindLabel, marker.note)
                if (highlightedText != null) {
                    Text(highlightedText, color = MaterialTheme.colorScheme.onSecondaryContainer)
                } else {
                    Text(markerText, color = MaterialTheme.colorScheme.onSecondaryContainer)
                }
            }
            IconAction(R.drawable.ic_pencil, R.string.marker_edit, onClick = onEdit)
            IconAction(R.drawable.ic_trash, R.string.common_delete, onClick = onDelete)
        }
    }
}

@Composable
private fun CopyTranscriptDialog(conversation: Conversation, onDismiss: () -> Unit) {
    val ui = LocalUi.current
    val clipboard = LocalClipboard.current
    val scope = rememberCoroutineScope()
    val localeTag = stringResource(R.string.locale_tag)
    var preset by rememberSaveable { mutableStateOf(CopyPreset.MEETING_FULL) }
    var mergeSpeakers by rememberSaveable { mutableStateOf(true) }
    var useCorrected by rememberSaveable { mutableStateOf(true) }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.copy_dialog_title)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(Space.xs)) {
                for (option in CopyPreset.entries) {
                    RadioLine(
                        title = stringResource(option.label()),
                        subtitle = stringResource(option.hint()),
                        selected = preset == option,
                    ) { preset = option }
                }
                Row(
                    Modifier.fillMaxWidth().heightIn(min = Sizes.touch)
                        .toggleable(mergeSpeakers, role = Role.Checkbox) { mergeSpeakers = it },
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(Space.s),
                ) {
                    Checkbox(mergeSpeakers, onCheckedChange = null)
                    Text(stringResource(R.string.copy_option_merge_speakers))
                }
                Row(
                    Modifier.fillMaxWidth().heightIn(min = Sizes.touch)
                        .toggleable(useCorrected, role = Role.Checkbox) { useCorrected = it },
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(Space.s),
                ) {
                    Checkbox(useCorrected, onCheckedChange = null)
                    Text(stringResource(R.string.copy_option_use_corrected))
                }
            }
        },
        dismissButton = { TextAction(R.string.common_cancel, onClick = onDismiss) },
        confirmButton = {
            TextAction(R.string.copy_dialog_action) {
                val options = defaultCopyOptions(
                    localeTag = localeTag,
                    mergeConsecutiveSpeaker = mergeSpeakers,
                    useCorrectedText = useCorrected,
                )
                val tzOffset = tzOffsetMinutesAt(conversation.createdAt)
                onDismiss()
                scope.launch {
                    try {
                        val formatted = ui.data.io {
                            formatTranscriptForCopy(conversation.id, preset, options, tzOffset)
                        }
                        clipboard.setClipEntry(ClipData.newPlainText(conversation.id, formatted).toClipEntry())
                        ui.act.show(R.string.conversation_copied)
                    } catch (e: uniffi.weft.CoreException) {
                        ui.act.show(e.problem().toText())
                    }
                }
            }
        },
    )
}

@Composable
private fun MarkerDialog(
    titleRes: Int,
    initialKind: MarkerKind,
    initialNote: String,
    onDismiss: () -> Unit,
    onSave: (MarkerKind, String) -> Unit,
) {
    var kind by rememberSaveable { mutableStateOf(initialKind) }
    var note by rememberSaveable { mutableStateOf(initialNote) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(titleRes)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(Space.m)) {
                Text(stringResource(R.string.marker_kind_label), style = MaterialTheme.typography.titleSmall)
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(Space.s),
                    verticalArrangement = Arrangement.spacedBy(Space.xs),
                ) {
                    for (option in MarkerKind.entries) {
                        FilterChip(
                            selected = kind == option,
                            onClick = { kind = option },
                            label = { Text(stringResource(option.label())) },
                        )
                    }
                }
                OutlinedTextField(
                    note,
                    { note = it },
                    Modifier.fillMaxWidth(),
                    label = { Text(stringResource(R.string.marker_note_label)) },
                    minLines = 2,
                )
            }
        },
        dismissButton = { TextAction(R.string.common_cancel, onClick = onDismiss) },
        confirmButton = {
            TextAction(R.string.common_save) {
                onDismiss()
                onSave(kind, note)
            }
        },
    )
}

@Composable
private fun EditSegmentDialog(
    segment: Segment,
    onDismiss: () -> Unit,
    onSave: (String) -> Unit,
    onRestoreRaw: () -> Unit,
) {
    var draft by rememberSaveable { mutableStateOf(segment.text) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.segment_edit_title)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(Space.s)) {
                OutlinedTextField(
                    draft,
                    { draft = it },
                    Modifier.fillMaxWidth(),
                    label = { Text(stringResource(R.string.segment_text_label)) },
                    minLines = 3,
                )
                FlowRow(horizontalArrangement = Arrangement.spacedBy(Space.xs)) {
                    TextAction(R.string.segment_mask_redacted) { draft = REDACTED_MASK }
                    if (segment.rawText != null) {
                        TextAction(R.string.segment_restore_raw) {
                            onDismiss()
                            onRestoreRaw()
                        }
                    }
                }
            }
        },
        dismissButton = { TextAction(R.string.common_cancel, onClick = onDismiss) },
        confirmButton = {
            val changed = draft.trim().isNotEmpty() && draft.trim() != segment.text.trim()
            TextAction(R.string.common_save, enabled = changed) {
                onDismiss()
                onSave(draft.trim())
            }
        },
    )
}

@Composable
private fun SpeakersDialog(conversation: Conversation, onDismiss: () -> Unit) {
    val ui = LocalUi.current
    val resources = LocalResources.current
    val speakerIds = remember(conversation.segments, conversation.speakerNames) {
        conversationSpeakerIds(conversation)
    }
    var mergingFromId by rememberSaveable { mutableLongStateOf(-1L) }
    var confirmMergeTargetId by rememberSaveable { mutableLongStateOf(-1L) }

    if (mergingFromId >= 0L && confirmMergeTargetId >= 0L) {
        val fromName = resolveSpeakerName(mergingFromId, conversation.speakerNames) {
            resources.getString(R.string.speaker, it)
        }
        val targetName = resolveSpeakerName(confirmMergeTargetId, conversation.speakerNames) {
            resources.getString(R.string.speaker, it)
        }
        val from = mergingFromId
        val target = confirmMergeTargetId
        ConfirmDialog(
            title = stringResource(R.string.speakers_merge_confirm_title),
            body = stringResource(R.string.speakers_merge_confirm_body, fromName, targetName),
            confirm = R.string.speakers_merge_confirm_action,
            onDismiss = { confirmMergeTargetId = -1L },
        ) {
            confirmMergeTargetId = -1L
            mergingFromId = -1L
            ui.act.run {
                val merged = ui.data.io { mergeSpeakers(conversation.id, from, target) }
                ui.act.show(text(R.string.speakers_merged, merged.toInt()))
            }
        }
        return
    }

    if (mergingFromId >= 0L) {
        val fromName = resolveSpeakerName(mergingFromId, conversation.speakerNames) {
            resources.getString(R.string.speaker, it)
        }
        val targets = speakerIds.filter { it != mergingFromId }
        AlertDialog(
            onDismissRequest = { mergingFromId = -1L },
            title = { Text(stringResource(R.string.speakers_merge_into, fromName)) },
            text = {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    for (targetId in targets) {
                        val targetName = resolveSpeakerName(targetId, conversation.speakerNames) {
                            resources.getString(R.string.speaker, it)
                        }
                        RadioLine(targetName, null, selected = false) {
                            confirmMergeTargetId = targetId
                        }
                    }
                }
            },
            confirmButton = { TextAction(R.string.common_cancel) { mergingFromId = -1L } },
        )
        return
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.speakers_title)) },
        text = {
            if (speakerIds.isEmpty()) {
                Hint(stringResource(R.string.speakers_empty))
            } else {
                Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(Space.m)) {
                    for (speakerId in speakerIds) {
                        val count = conversation.segments.count { it.speakerId == speakerId }
                        val savedName = conversation.speakerNames[speakerId].orEmpty()
                        var nameDraft by rememberSaveable(conversation.id, speakerId, savedName) {
                            mutableStateOf(savedName)
                        }
                        val number = speakerId.toInt() + 1
                        Column(verticalArrangement = Arrangement.spacedBy(Space.xs)) {
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(Space.s),
                            ) {
                                Box(
                                    Modifier.size(Sizes.badge).background(
                                        SpeakerColors[speakerId.mod(SpeakerColors.size)],
                                        CircleShape,
                                    ),
                                    contentAlignment = Alignment.Center,
                                ) {
                                    Text("$number", color = OnSpeaker, style = MaterialTheme.typography.labelMedium)
                                }
                                Column(Modifier.weight(1f)) {
                                    Text(
                                        resolveSpeakerName(speakerId, conversation.speakerNames) {
                                            resources.getString(R.string.speaker, it)
                                        },
                                        style = MaterialTheme.typography.titleSmall,
                                    )
                                    Hint(stringResource(R.string.speakers_segment_count, count))
                                }
                            }
                            OutlinedTextField(
                                nameDraft,
                                { nameDraft = it },
                                Modifier.fillMaxWidth(),
                                label = { Text(stringResource(R.string.speakers_name_hint)) },
                                singleLine = true,
                            )
                            FlowRow(
                                Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.End,
                            ) {
                                if (speakerIds.size >= 2) {
                                    TextAction(R.string.speakers_merge) { mergingFromId = speakerId }
                                }
                                TextAction(R.string.speakers_rename, enabled = nameDraft.trim() != savedName.trim()) {
                                    ui.act.run(R.string.speakers_renamed) {
                                        ui.data.io { renameSpeaker(conversation.id, speakerId, nameDraft.trim()) }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        },
        confirmButton = { TextAction(R.string.common_close, onClick = onDismiss) },
    )
}

@Composable
private fun SplitConversationDialog(
    conversation: Conversation,
    onDismiss: () -> Unit,
    onSplit: (Long) -> Unit,
) {
    val indices = remember(conversation.segments) { conversationSplitIndices(conversation) }
    var splitIndex by rememberSaveable(conversation.id) {
        mutableIntStateOf(conversation.segments.size / 2)
    }
    val safeIndex = splitIndex.coerceIn(1, (conversation.segments.size - 1).coerceAtLeast(1))
    val targetAtMs = computeConversationSplitAtMs(conversation, safeIndex)
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.conversation_split_title)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(Space.s)) {
                Hint(stringResource(R.string.conversation_split_body))
                for (index in indices) {
                    val seg = conversation.segments[index]
                    val timeLabel = segmentTimestampMs(conversation.createdAt, seg)?.let {
                        TimeFormats.formatSegmentTimestamp(it, conversation.createdAt)
                    }
                    val snippet = seg.text.trim().take(60)
                    RadioLine(
                        title = listOfNotNull(timeLabel, snippet.ifEmpty { null }).joinToString(" · "),
                        subtitle = null,
                        selected = index == safeIndex,
                    ) { splitIndex = index }
                }
            }
        },
        dismissButton = { TextAction(R.string.common_cancel, onClick = onDismiss) },
        confirmButton = {
            TextAction(R.string.conversation_split_confirm, enabled = targetAtMs != null) {
                val atMs = targetAtMs ?: return@TextAction
                onDismiss()
                onSplit(atMs)
            }
        },
    )
}

@Composable
private fun CorrectionSuggestionsCard(
    conversationId: String,
    suggestions: List<CorrectionSuggestion>,
) {
    val ui = LocalUi.current
    AppCard(Modifier.padding(top = Space.s)) {
        Column(Modifier.padding(Space.l), Arrangement.spacedBy(Space.s)) {
            Text(stringResource(R.string.corrections_title), style = MaterialTheme.typography.titleMedium)
            Hint(stringResource(R.string.corrections_hint))
            for (suggestion in suggestions) {
                Column(Modifier.fillMaxWidth()) {
                    Text(stringResource(R.string.replacements_pair, suggestion.from, suggestion.to))
                    FlowRow(
                        Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.End,
                        itemVerticalAlignment = Alignment.CenterVertically,
                    ) {
                        TextAction(R.string.corrections_dismiss) {
                            ui.act.run { ui.data.io { dismissCorrectionSuggestion(conversationId, suggestion.from) } }
                        }
                        TextAction(R.string.corrections_accept) {
                            ui.act.run {
                                val updated = ui.data.io {
                                    acceptCorrectionSuggestion(conversationId, suggestion.from, suggestion.to)
                                }
                                ui.data.refreshSettings()
                                ui.act.show(
                                    if (updated > 0u) {
                                        text(R.string.corrections_accepted_updated, updated.toInt())
                                    } else {
                                        text(R.string.corrections_accepted_none)
                                    },
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun FragmentNotice(id: String) {
    val ui = LocalUi.current
    NoticeCard(
        R.drawable.ic_info,
        stringResource(R.string.fragment_label),
        MaterialTheme.colorScheme.primary,
        stringResource(R.string.fragment_body),
    ) {
        TextAction(R.string.fragment_keep) { ui.act.run(R.string.common_saved) { ui.data.io { setFragment(id, false) } } }
    }
}

@Composable
private fun JobNotice(job: Job) {
    val ui = LocalUi.current
    val problem = job.problem()
    if (problem == null) {
        NoticeCard(R.drawable.ic_hourglass, stringResource(job.label()), MaterialTheme.colorScheme.primary)
    } else {
        NoticeCard(R.drawable.ic_triangle_exclamation_point, stringResource(problem.text), detail = problem.detail) {
            TextAction(R.string.common_retry) { ui.act.run { ui.data.io { retryJobs() } } }
        }
    }
}

@Composable
private fun EditDialog(conversation: Conversation, focusTitle: Boolean = false, onDismiss: () -> Unit) {
    val ui = LocalUi.current
    var title by rememberSaveable(conversation.id) { mutableStateOf(conversation.title) }
    var summary by rememberSaveable(conversation.id) { mutableStateOf(conversation.summary) }
    val titleFocus = remember { FocusRequester() }
    LaunchedEffect(conversation.id, focusTitle) {
        if (focusTitle) {
            try {
                titleFocus.requestFocus()
            } catch (_: IllegalStateException) {
                // 다이얼로그 입력란 연결 직전 타이밍에는 포커스 요청을 건너뛴다.
            }
        }
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.conversation_edit)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(Space.m)) {
                OutlinedTextField(
                    title,
                    { title = it },
                    Modifier.fillMaxWidth().focusRequester(titleFocus),
                    label = { Text(stringResource(R.string.field_title)) },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Next),
                )
                OutlinedTextField(
                    summary,
                    { summary = it },
                    Modifier.fillMaxWidth(),
                    label = { Text(stringResource(R.string.conversation_summary)) },
                    minLines = 3,
                )
            }
        },
        dismissButton = { TextAction(R.string.common_cancel, onClick = onDismiss) },
        confirmButton = {
            val changed = title.trim() != conversation.title || summary.trim() != conversation.summary
            TextAction(R.string.common_save, enabled = changed) {
                onDismiss()
                ui.act.run(R.string.common_saved) { ui.data.io { editConversation(conversation.id, title, summary) } }
            }
        },
    )
}

private fun releaseMediaPlayer(player: MediaPlayer?) {
    if (player == null) return
    try {
        player.stop()
    } catch (_: IllegalStateException) {
        // 준비 전이거나 이미 멈춘 플레이어는 무시한다.
    }
    try {
        player.release()
    } catch (_: RuntimeException) {
        // 해제 중 오류는 무시한다.
    }
}
