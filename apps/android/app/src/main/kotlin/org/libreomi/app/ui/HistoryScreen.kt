package org.libreomi.app.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBars
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import java.time.LocalDate
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.FlowPreview
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.debounce
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.withContext
import org.libreomi.app.AppData
import org.libreomi.app.R
import org.libreomi.app.platform.LocalCalendarInfo
import org.libreomi.app.platform.hasCalendarPermission
import org.libreomi.app.platform.queryLocalCalendars
import org.libreomi.app.platform.rememberAudioImporter
import uniffi.weft.ConversationSummary
import uniffi.weft.SearchMatchRange
import uniffi.weft.SearchSnippet
import uniffi.weft.Topic
import uniffi.weft.searchMatchRanges

internal const val HISTORY_FULL_ACTIONS_MIN_WIDTH_DP = 420f

/**
 * 2패인 좌측 폭이 좁을 때(예: Medium 세로 또는 실제 패인 폭 < 420dp) 상단 바 액션을
 * 핵심 버튼 + 더보기 메뉴로 접어 `기록` 제목이 `...`로 잘리지 않게 한다.
 */
internal fun shouldCollapseHistoryActions(
    inTwoPane: Boolean,
    widthClass: WidthClass,
    paneWidthDp: Float? = null,
): Boolean {
    if (!inTwoPane) return false
    if (paneWidthDp != null && paneWidthDp > 0f) return paneWidthDp < HISTORY_FULL_ACTIONS_MIN_WIDTH_DP
    return widthClass != WidthClass.EXPANDED
}

/** 요약이 비어 있으면 전사 발췌(preview)를 보조 텍스트로 돌려준다. */
internal fun conversationListSecondaryText(conversation: ConversationSummary): String? =
    conversation.summary.ifBlank { conversation.preview }.takeIf { it.isNotBlank() }

/** 검색어에 맞는 목록. `more`면 뒤에 더 있다. */
data class HistoryPage(
    val query: String,
    val items: List<ConversationSummary>,
    val more: Boolean,
    val titleMatches: Map<String, List<SearchMatchRange>> = emptyMap(),
    val snippets: Map<String, SearchSnippet> = emptyMap(),
)

@OptIn(ExperimentalCoroutinesApi::class, FlowPreview::class)
class HistoryModel(private val data: AppData) : ViewModel() {
    val query = MutableStateFlow("")
    private val pages = MutableStateFlow(1)

    /** null이면 고르는 중이 아니다. */
    val selected = MutableStateFlow<Set<String>?>(null)

    /** 캘린더 보기 → 대화 열기 → 복귀 첫 프레임에서 스크롤 위치가 클램핑되지 않게 범위를 기억한다. */
    var calendarConversationsCache: CalendarConversationsCache? = null
    var calendarEventsCache: CalendarEventsCache? = null

    val page: Flow<HistoryPage> = combine(
        query.map { it.trim() }.debounce { if (it.isEmpty()) 0L else SEARCH_DELAY_MS }.distinctUntilChanged(),
        pages,
        ::Pair,
    ).flatMapLatest { (query, pages) ->
        // 쪽을 이어 붙이지 않고 늘려 읽는다. 그사이 목록이 바뀌어도 빠지거나 겹치지 않는다.
        val limit = pages * PAGE
        data.watch(Topic.CONVERSATIONS) {
            val items = conversations(query, limit.toUInt(), 0u)
            if (query.isEmpty()) {
                HistoryPage(query, items, items.size == limit)
            } else {
                val titleMatches = buildMap {
                    for (item in items) {
                        if (item.title.isNotBlank()) {
                            val ranges = searchMatchRanges(item.title, query)
                            if (ranges.isNotEmpty()) put(item.id, ranges)
                        }
                    }
                }
                val snippets = buildMap {
                    for (item in items) {
                        val snippet = buildConversationListSearchSnippet(item, query) { conversation(item.id) }
                        if (snippet != null && snippet.text.isNotBlank()) put(item.id, snippet)
                    }
                }
                HistoryPage(query, items, items.size == limit, titleMatches, snippets)
            }
        }
    }

    fun search(text: String) {
        query.value = text
        pages.value = 1
    }

    fun more(shown: Int) {
        if (shown == pages.value * PAGE) pages.value++
    }

    fun toggle(id: String) {
        val now = selected.value.orEmpty()
        selected.value = if (id in now) now - id else now + id
    }

    /** 아직 읽지 않은 쪽까지 고른다. */
    suspend fun selectAll() {
        val query = query.value.trim()
        selected.value = data.io { conversations(query, UInt.MAX_VALUE, 0u) }.map { it.id }.toSet()
    }

    suspend fun deleteSelected(): Set<String> {
        val ids = selected.value.orEmpty()
        selected.value = null
        data.io { ids.forEach { deleteConversation(it) } }
        return ids
    }

    companion object {
        const val PAGE = 50
        private const val SEARCH_DELAY_MS = 250L
    }
}

@Composable
fun HistoryScreen(
    selectedConversationId: String? = null,
    searchQuery: String = "",
    onSearchQueryChange: (String) -> Unit = {},
    onSelectConversation: (String?) -> Unit = {},
) {
    val ui = LocalUi.current
    val adaptive = LocalWindowAdaptiveInfo.current
    val twoPane = adaptive.useTwoPane
    val openConversation: (String, String) -> Unit = { id, activeQuery ->
        onSelectConversation(id)
        if (!twoPane) ui.go(Routes.conversation(id, activeQuery))
    }
    if (!twoPane) {
        HistoryListPane(
            highlightedConversationId = null,
            inTwoPane = false,
            onSearchQueryChange = onSearchQueryChange,
            onOpenConversation = openConversation,
            onDeletedIds = { ids -> if (selectedConversationId in ids) onSelectConversation(null) },
        )
        return
    }
    AdaptiveTwoPane(
        info = adaptive,
        listPane = {
            HistoryListPane(
                highlightedConversationId = selectedConversationId,
                inTwoPane = true,
                onSearchQueryChange = onSearchQueryChange,
                onOpenConversation = openConversation,
                onDeletedIds = { ids -> if (selectedConversationId in ids) onSelectConversation(null) },
            )
        },
        detailPane = {
            if (selectedConversationId != null) {
                ConversationScreen(
                    id = selectedConversationId,
                    initialSearchQuery = searchQuery,
                    onDeleted = { onSelectConversation(null) },
                    onSplitCreated = { newId -> onSelectConversation(newId) },
                )
            } else {
                Box(
                    Modifier
                        .fillMaxSize()
                        .windowInsetsPadding(
                            WindowInsets.systemBars.union(WindowInsets.displayCutout)
                                .only(WindowInsetsSides.Vertical + WindowInsetsSides.End),
                        ),
                ) {
                    Placeholder(
                        R.drawable.ic_rotate_ccw_clock,
                        stringResource(R.string.history_select_prompt),
                        stringResource(R.string.history_select_prompt_hint),
                    )
                }
            }
        },
    )
}

@Composable
private fun HistoryListPane(
    highlightedConversationId: String?,
    inTwoPane: Boolean,
    onSearchQueryChange: (String) -> Unit,
    onOpenConversation: (id: String, query: String) -> Unit,
    onDeletedIds: (Set<String>) -> Unit,
) {
    val ui = LocalUi.current
    val context = LocalContext.current
    val adaptive = LocalWindowAdaptiveInfo.current
    val model = viewModel { HistoryModel(ui.data) }
    val list = rememberLoad("history") { model.page }
    val query by model.query.collectAsStateWithLifecycle()
    val debouncedQuery = list.valueOrNull()?.query.orEmpty()
    val selected by model.selected.collectAsStateWithLifecycle()
    val settings by ui.data.settings.collectAsStateWithLifecycle()
    var searching by rememberSaveable { mutableStateOf(false) }
    var deleting by rememberSaveable { mutableStateOf(false) }
    var overflowMenu by rememberSaveable { mutableStateOf(false) }
    var viewMode by rememberSaveable { mutableStateOf(HistoryViewMode.LIST) }
    var selectedDateIso by rememberSaveable { mutableStateOf(LocalDate.now().toString()) }
    var showCalendarFilter by rememberSaveable { mutableStateOf(false) }
    val calendarListState = rememberLazyListState()
    val selectedDate = remember(selectedDateIso) { LocalDate.parse(selectedDateIso) }
    val selecting = selected != null
    LaunchedEffect(searching, viewMode, debouncedQuery) {
        onSearchQueryChange(if (searching && viewMode == HistoryViewMode.LIST) debouncedQuery else "")
    }

    val calendarGranted = rememberOnResume { hasCalendarPermission(context) }
    var localCalendars by remember { mutableStateOf<List<LocalCalendarInfo>>(emptyList()) }
    LaunchedEffect(calendarGranted, viewMode, showCalendarFilter) {
        localCalendars = if (calendarGranted && (viewMode == HistoryViewMode.CALENDAR || showCalendarFilter)) {
            withContext(Dispatchers.IO) { queryLocalCalendars(context) }
        } else {
            emptyList()
        }
    }
    val requestCalendarPermission = rememberPermission(Need.CALENDAR) {
        showCalendarFilter = true
    }
    val importAudio = rememberAudioImporter()

    fun stopSearching() {
        searching = false
        model.search("")
    }
    BackHandler(searching) { stopSearching() }
    BackHandler(selecting) { model.selected.value = null }

    BoxWithConstraints(Modifier.fillMaxSize()) {
        val collapseActions = shouldCollapseHistoryActions(
            inTwoPane = inTwoPane,
            widthClass = adaptive.widthClass,
            paneWidthDp = maxWidth.value,
        )
        Screen(
            selected?.let { stringResource(R.string.history_selected, it.size) } ?: stringResource(R.string.tab_history),
            canGoBack = false,
            navigation = if (selecting) {
                { IconAction(R.drawable.ic_x, R.string.common_cancel) { model.selected.value = null } }
            } else {
                null
            },
            actions = {
                if (selecting) {
                    IconAction(R.drawable.ic_copy_check, R.string.history_select_all) { ui.act.run { model.selectAll() } }
                    IconAction(R.drawable.ic_trash, R.string.history_delete_selected, selected.orEmpty().isNotEmpty()) {
                        deleting = true
                    }
                } else if (collapseActions) {
                    if (viewMode == HistoryViewMode.CALENDAR) {
                        IconAction(R.drawable.ic_sliders_horizontal, R.string.calendar_filter) {
                            showCalendarFilter = true
                        }
                    } else {
                        IconAction(R.drawable.ic_search, R.string.common_search) {
                            if (searching) stopSearching() else searching = true
                        }
                    }
                    IconAction(R.drawable.ic_ellipsis_vertical, R.string.common_more) { overflowMenu = true }
                    DropdownMenu(overflowMenu, { overflowMenu = false }) {
                        DropdownMenuItem(
                            text = { Text(stringResource(R.string.import_audio_action)) },
                            leadingIcon = { AppIcon(R.drawable.ic_upload, null, Modifier.size(Sizes.iconSmall)) },
                            onClick = {
                                overflowMenu = false
                                importAudio()
                            },
                        )
                        if (viewMode == HistoryViewMode.LIST) {
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.history_select)) },
                                leadingIcon = { AppIcon(R.drawable.ic_list_checks, null, Modifier.size(Sizes.iconSmall)) },
                                onClick = {
                                    overflowMenu = false
                                    model.selected.value = emptySet()
                                },
                            )
                        }
                        DropdownMenuItem(
                            text = { Text(stringResource(R.string.chat_title)) },
                            leadingIcon = { AppIcon(R.drawable.ic_message_circle, null, Modifier.size(Sizes.iconSmall)) },
                            onClick = {
                                overflowMenu = false
                                ui.go(Routes.CHAT)
                            },
                        )
                    }
                } else if (viewMode == HistoryViewMode.CALENDAR) {
                    IconAction(R.drawable.ic_upload, R.string.import_audio_action, onClick = importAudio)
                    IconAction(R.drawable.ic_sliders_horizontal, R.string.calendar_filter) {
                        showCalendarFilter = true
                    }
                    IconAction(R.drawable.ic_message_circle, R.string.chat_title) { ui.go(Routes.CHAT) }
                } else {
                    IconAction(R.drawable.ic_upload, R.string.import_audio_action, onClick = importAudio)
                    IconAction(R.drawable.ic_search, R.string.common_search) {
                        if (searching) stopSearching() else searching = true
                    }
                    IconAction(R.drawable.ic_list_checks, R.string.history_select) { model.selected.value = emptySet() }
                    IconAction(R.drawable.ic_message_circle, R.string.chat_title) { ui.go(Routes.CHAT) }
                }
            },
        ) { padding ->
        Column(Modifier.padding(padding).fillMaxSize()) {
            if (!selecting && !searching) {
                val segmentColors = SegmentedButtonDefaults.colors(
                    activeContainerColor = MaterialTheme.colorScheme.primaryContainer,
                    activeContentColor = MaterialTheme.colorScheme.onPrimaryContainer,
                )
                SingleChoiceSegmentedButtonRow(
                    Modifier.fillMaxWidth().padding(horizontal = Space.l, vertical = Space.xs),
                ) {
                    SegmentedButton(
                        selected = viewMode == HistoryViewMode.LIST,
                        onClick = { viewMode = HistoryViewMode.LIST },
                        shape = SegmentedButtonDefaults.itemShape(0, 2),
                        colors = segmentColors,
                        icon = { AppIcon(R.drawable.ic_list, null, Modifier.size(Sizes.iconSmall)) },
                    ) { Text(stringResource(R.string.history_view_list)) }
                    SegmentedButton(
                        selected = viewMode == HistoryViewMode.CALENDAR,
                        onClick = { viewMode = HistoryViewMode.CALENDAR },
                        shape = SegmentedButtonDefaults.itemShape(1, 2),
                        colors = segmentColors,
                        icon = { AppIcon(R.drawable.ic_calendar, null, Modifier.size(Sizes.iconSmall)) },
                    ) { Text(stringResource(R.string.history_view_calendar)) }
                }
            }
            if (searching && viewMode == HistoryViewMode.LIST) SearchField(query, model::search, ::stopSearching)
            HeldJobsCard()
            if (viewMode == HistoryViewMode.CALENDAR && !selecting) {
                val calendarColors = remember(localCalendars) {
                    localCalendars.associate { it.id to it.colorArgb }
                }
                HistoryCalendarView(
                    selectedDate = selectedDate,
                    onSelectDate = { selectedDateIso = it.toString() },
                    calendarColors = calendarColors,
                    selectedConversationId = highlightedConversationId,
                    listState = calendarListState,
                    cachedConversations = model.calendarConversationsCache,
                    onCacheConversations = { model.calendarConversationsCache = it },
                    cachedEvents = model.calendarEventsCache,
                    onCacheEvents = { model.calendarEventsCache = it },
                    onOpenConversation = { id -> onOpenConversation(id, "") },
                )
            } else {
                LoadContent(list) { page ->
                    when {
                        page.items.isNotEmpty() -> ConversationList(
                            page = page,
                            model = model,
                            liveQuery = if (searching) query.trim() else "",
                            selected = selected,
                            highlightedConversationId = highlightedConversationId,
                            onOpenConversation = onOpenConversation,
                            onDeletedId = { id -> onDeletedIds(setOf(id)) },
                        )
                        page.query.isNotEmpty() -> Placeholder(
                            R.drawable.ic_search_x,
                            stringResource(R.string.history_no_results, page.query),
                            stringResource(R.string.history_no_results_hint),
                        )
                        else -> Placeholder(
                            R.drawable.ic_rotate_ccw_clock,
                            stringResource(R.string.history_empty),
                            stringResource(R.string.history_empty_hint),
                        ) { MainButton(R.string.history_go_live) { ui.go(Routes.LIVE) } }
                    }
                }
            }
        }
    }
    }
    if (deleting) {
        ConfirmDialog(
            stringResource(R.string.history_delete_title),
            stringResource(R.string.history_delete_many, selected.orEmpty().size),
            R.string.common_delete,
            onDismiss = { deleting = false },
        ) {
            ui.act.run(R.string.common_deleted) {
                val ids = model.deleteSelected()
                onDeletedIds(ids)
            }
        }
    }
    if (showCalendarFilter) {
        CalendarFilterDialog(
            calendars = localCalendars,
            permissionGranted = calendarGranted,
            visibleIds = settings.visibleCalendarIds.toSet(),
            onRequestPermission = requestCalendarPermission,
            onSave = { nextIds ->
                ui.act.run(R.string.common_saved) {
                    ui.data.updateSettings { copy(visibleCalendarIds = nextIds.toList().sorted()) }
                }
            },
            onDismiss = { showCalendarFilter = false },
        )
    }
}

@Composable
private fun SearchField(query: String, onChange: (String) -> Unit, onClose: () -> Unit) = OutlinedTextField(
    query,
    onChange,
    Modifier.fillMaxWidth().padding(horizontal = Space.l, vertical = Space.xs),
    label = { Text(stringResource(R.string.history_search_hint)) },
    leadingIcon = { AppIcon(R.drawable.ic_search, null) },
    trailingIcon = { IconAction(R.drawable.ic_x, R.string.history_search_close, onClick = onClose) },
    singleLine = true,
    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
)

/** 사용자가 손봐야 하는 작업이 있을 때만 나온다. */
@Composable
private fun HeldJobsCard() {
    val ui = LocalUi.current
    val held = rememberJobs().valueOrNull().orEmpty().count { it.held }
    if (held == 0) return
    Column(Modifier.padding(horizontal = Space.l, vertical = Space.xs)) {
        NoticeCard(R.drawable.ic_triangle_exclamation_point, stringResource(R.string.queue_held_count, held)) {
            TextAction(R.string.common_view) { ui.go(Routes.QUEUE) }
        }
    }
}

@Composable
private fun ConversationList(
    page: HistoryPage,
    model: HistoryModel,
    liveQuery: String,
    selected: Set<String>?,
    highlightedConversationId: String?,
    onOpenConversation: (id: String, query: String) -> Unit,
    onDeletedId: (String) -> Unit,
) {
    val ui = LocalUi.current
    val state = rememberLazyListState()
    LaunchedEffect(page) {
        if (!page.more) return@LaunchedEffect
        snapshotFlow { state.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0 }
            .collect { if (it >= page.items.size - 10) model.more(page.items.size) }
    }
    // 새 검색은 처음부터 보인다.
    LaunchedEffect(page.query) { state.scrollToItem(0) }
    var deleting by rememberSaveable { mutableStateOf<String?>(null) }
    LazyColumn(
        Modifier.fillMaxSize(),
        state,
        PaddingValues(Space.l),
        verticalArrangement = Arrangement.spacedBy(Space.s),
    ) {
        items(page.items, key = { it.id }) { conversation ->
            val open = { onOpenConversation(conversation.id, liveQuery) }
            val highlighted = selected == null && conversation.id == highlightedConversationId
            val titleMatches = page.titleMatches[conversation.id].orEmpty()
            val snippet = page.snippets[conversation.id]
            if (selected == null) {
                SwipeToDelete({ deleting = conversation.id }) {
                    ConversationCard(
                        conversation = conversation,
                        checked = null,
                        highlighted = highlighted,
                        titleMatches = titleMatches,
                        snippet = snippet,
                        onClick = open,
                    ) { model.toggle(conversation.id) }
                }
            } else {
                val toggle = { model.toggle(conversation.id) }
                ConversationCard(
                    conversation = conversation,
                    checked = conversation.id in selected,
                    highlighted = false,
                    titleMatches = titleMatches,
                    snippet = snippet,
                    onClick = toggle,
                    onLongClick = toggle,
                )
            }
        }
    }
    deleting?.let { id ->
        ConfirmDialog(
            stringResource(R.string.history_delete_title),
            stringResource(R.string.history_delete_one),
            R.string.common_delete,
            onDismiss = { deleting = null },
        ) {
            ui.act.run(R.string.common_deleted) {
                ui.data.io { deleteConversation(id) }
                onDeletedId(id)
            }
        }
    }
}

@Composable
private fun ConversationCard(
    conversation: ConversationSummary,
    checked: Boolean?,
    highlighted: Boolean,
    titleMatches: List<SearchMatchRange> = emptyList(),
    snippet: SearchSnippet? = null,
    onClick: () -> Unit,
    onLongClick: () -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val secondaryColor = if (highlighted) scheme.onPrimaryContainer else scheme.onSurfaceVariant
    val highlightStyle = remember(scheme.searchHighlight, scheme.onSearchHighlight) {
        SpanStyle(
            background = scheme.searchHighlight,
            color = scheme.onSearchHighlight,
            fontWeight = FontWeight.W600,
        )
    }
    AppCard(color = if (highlighted) scheme.primaryContainer else scheme.surfaceContainer) {
        Row(
            Modifier.combinedClickable(
                onLongClickLabel = stringResource(R.string.history_select),
                onLongClick = onLongClick,
                onClick = onClick,
            ).semantics {
                if (checked != null) selected = checked else if (highlighted) selected = true
            }.fillMaxWidth().padding(Space.l),
            horizontalArrangement = Arrangement.spacedBy(Space.m),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (checked != null) Checkbox(checked, null)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(Space.xs)) {
                val titleText = conversation.title.ifBlank { stringResource(R.string.untitled) }
                if (titleMatches.isNotEmpty() && conversation.title.isNotBlank()) {
                    Text(
                        text = remember(titleText, titleMatches, highlightStyle) {
                            buildHighlightedTextFromFfi(titleText, titleMatches, highlightStyle)
                        },
                        style = MaterialTheme.typography.titleMedium,
                    )
                } else {
                    Text(
                        titleText,
                        style = MaterialTheme.typography.titleMedium,
                    )
                }
                if (snippet != null && snippet.text.isNotBlank()) {
                    Text(
                        text = remember(snippet, highlightStyle) {
                            buildHighlightedTextFromFfi(snippet.text, snippet.matches, highlightStyle)
                        },
                        color = secondaryColor,
                        style = MaterialTheme.typography.bodyMedium,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                } else {
                    conversationListSecondaryText(conversation)?.let { secondary ->
                        Text(
                            secondary,
                            color = secondaryColor,
                            style = MaterialTheme.typography.bodyMedium,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
                val metaStyle = MaterialTheme.typography.bodyMedium.copy(fontFeatureSettings = "tnum")
                Text(
                    text = TimeFormats.formatHistoryItemMeta(conversation.createdAt, conversation.durationMs),
                    color = secondaryColor,
                    style = metaStyle,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                val detailParts = listOfNotNull(
                    conversation.source?.let { stringResource(it.label()) },
                    if (conversation.fragment) stringResource(R.string.fragment_label) else null,
                )
                if (detailParts.isNotEmpty()) {
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(Space.s),
                        verticalArrangement = Arrangement.spacedBy(Space.hair),
                    ) {
                        detailParts.forEach { part ->
                            Text(
                                text = part,
                                color = secondaryColor,
                                style = MaterialTheme.typography.bodyMedium,
                                maxLines = 1,
                                softWrap = false,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                }
            }
        }
    }
}
