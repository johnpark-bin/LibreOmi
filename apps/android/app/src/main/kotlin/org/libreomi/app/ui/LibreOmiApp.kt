package org.libreomi.app.ui

import android.app.KeyguardManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import androidx.activity.compose.BackHandler
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.systemBars
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.ShortNavigationBar
import androidx.compose.material3.ShortNavigationBarItem
import androidx.compose.material3.ShortNavigationBarItemDefaults
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.WideNavigationRail
import androidx.compose.material3.WideNavigationRailItem
import androidx.compose.material3.WideNavigationRailValue
import androidx.compose.material3.rememberWideNavigationRailState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.core.content.ContextCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import androidx.navigation.NavGraph.Companion.findStartDestination
import androidx.navigation.NavHostController
import androidx.navigation.NavType
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import androidx.navigation.navArgument
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.receiveAsFlow
import org.libreomi.app.R
import uniffi.weft.Event
import uniffi.weft.Notice
import uniffi.weft.Source
import uniffi.weft.State

object Routes {
    const val LIVE = "live"
    const val HISTORY = "history"
    const val MEMORIES = "memories"
    const val TASKS = "tasks"
    const val SETTINGS = "settings"
    const val CONVERSATION_QUERY_ARG = "query"
    const val CONVERSATION = "conversation/{id}?query={query}"
    const val CHAT = "chat"
    const val STATS = "stats"
    const val DEVICE = "device"
    const val BUTTON_SETTINGS = "button-settings"
    const val SD_CARD = "sd"
    const val PROCESSING = "processing"
    const val CLOUD_MODELS = "cloud-models"
    const val SERVERS = "servers"
    const val SPEAKERS = "speakers"
    const val CALENDAR_SETTINGS = "calendar-settings"
    const val REPLACEMENTS = "replacements"
    const val MODELS = "models"
    const val MODELS_FILTERED = "models/{filter}"
    const val NOTES = "notes"
    const val MCP = "mcp"
    const val QUEUE = "queue"
    const val AUDIO_TEST = "audio-test"
    const val BATTERY = "battery"
    const val PERMISSIONS = "permissions"
    const val PRIVACY = "privacy"
    const val ABOUT = "about"

    fun conversation(id: String, query: String = ""): String {
        val encodedId = encodeRouteQueryArg(id)
        val trimmed = query.trim()
        return if (trimmed.isEmpty()) {
            "conversation/$encodedId"
        } else {
            "conversation/$encodedId?$CONVERSATION_QUERY_ARG=${encodeRouteQueryArg(trimmed)}"
        }
    }

    fun models(filter: ModelFilter = ModelFilter.ALL): String = when (filter) {
        ModelFilter.ALL -> MODELS
        ModelFilter.STT, ModelFilter.LLM, ModelFilter.DIARIZATION -> "models/${filter.routeArg}"
    }
}

private enum class Tab(val route: String, @param:StringRes val label: Int, @param:DrawableRes val icon: Int) {
    LIVE(Routes.LIVE, R.string.tab_live, R.drawable.ic_mic),
    HISTORY(Routes.HISTORY, R.string.tab_history, R.drawable.ic_rotate_ccw_clock),
    MEMORIES(Routes.MEMORIES, R.string.tab_memories, R.drawable.ic_lightbulb),
    TASKS(Routes.TASKS, R.string.tab_tasks, R.drawable.ic_circle_check),
    SETTINGS(Routes.SETTINGS, R.string.tab_settings, R.drawable.ic_settings),
}

internal data class LaunchRequestAction(
    val openRoute: String? = null,
    val consumeRoute: Boolean = false,
    val startPhoneMic: Boolean = false,
    val consumeStartSource: Boolean = false,
)

/**
 * 외부 인텐트의 화면 이동 요청(`ROUTE`)과 휴대폰 마이크 시작 요청(`EXTRA_START_SOURCE`)을 단일 경로로 결정한다.
 * `RESUMED` 상태이면서 잠금화면이 해제된 경우에만 포그라운드 마이크 시작을 허용해 중복 이동과 잠금화면 오작동을 막는다.
 */
internal fun resolveLaunchRequestAction(
    requestedRoute: String?,
    requestedStartSource: Source?,
    isResumed: Boolean,
    isKeyguardLocked: Boolean,
    sessionState: State?,
): LaunchRequestAction {
    val hasPhoneMicRequest = requestedStartSource == Source.PHONE_MIC
    val consumeUnsupportedSource = requestedStartSource != null && !hasPhoneMicRequest
    val canStartPhoneMic = hasPhoneMicRequest && isResumed && !isKeyguardLocked
    val shouldStartPhoneMic = canStartPhoneMic && (sessionState == null || sessionState == State.IDLE)

    val openRoute = when {
        canStartPhoneMic -> Routes.LIVE
        hasPhoneMicRequest && requestedRoute == Routes.LIVE -> null
        else -> requestedRoute
    }
    val consumeRoute = requestedRoute != null && (openRoute == requestedRoute || canStartPhoneMic)
    return LaunchRequestAction(
        openRoute = openRoute,
        consumeRoute = consumeRoute,
        startPhoneMic = shouldStartPhoneMic,
        consumeStartSource = canStartPhoneMic || consumeUnsupportedSource,
    )
}

@Composable
fun LibreOmiApp(
    services: Services,
    requested: String? = null,
    onOpened: () -> Unit = {},
    requestedStartSource: Source? = null,
    onStartSourceHandled: () -> Unit = {},
) = LibreOmiTheme {
    val nav = rememberNavController()
    val act = viewModel { Act() }
    val snackbar = remember { SnackbarHostState() }
    val ui = remember(services, act, nav) {
        Ui(services, act, snackbar, { nav.open(it) }, { nav.popBackStack() })
    }
    val settings by services.data.settings.collectAsStateWithLifecycle()
    val adaptive = rememberWindowAdaptiveInfo()
    CompositionLocalProvider(LocalUi provides ui, LocalWindowAdaptiveInfo provides adaptive) {
        // 저장에 실패해도 이번 실행에서는 넘어간다.
        var passed by rememberSaveable { mutableStateOf(false) }
        if (settings.rationaleShown || passed) {
            val startPhoneMic by rememberUpdatedState(rememberStartListening(Source.PHONE_MIC))
            val lifecycleOwner = LocalLifecycleOwner.current
            val lifecycleState by lifecycleOwner.lifecycle.currentStateFlow.collectAsStateWithLifecycle()
            val context = LocalContext.current
            val keyguardManager = remember(context) { context.getSystemService(KeyguardManager::class.java) }
            val keyguardLockedNow = keyguardManager?.isKeyguardLocked == true
            var unlockedTick by remember { mutableIntStateOf(0) }
            if (requestedStartSource != null && keyguardLockedNow) {
                DisposableEffect(context, keyguardManager) {
                    val receiver = object : BroadcastReceiver() {
                        override fun onReceive(ctx: Context?, intent: Intent?) {
                            unlockedTick++
                        }
                    }
                    ContextCompat.registerReceiver(
                        context,
                        receiver,
                        IntentFilter(Intent.ACTION_USER_PRESENT),
                        ContextCompat.RECEIVER_NOT_EXPORTED,
                    )
                    onDispose { context.unregisterReceiver(receiver) }
                }
            }
            AskForNotifications()
            Main(ui, nav)
            LaunchedEffect(requested, requestedStartSource, lifecycleState, unlockedTick) {
                val action = resolveLaunchRequestAction(
                    requestedRoute = requested,
                    requestedStartSource = requestedStartSource,
                    isResumed = lifecycleState.isAtLeast(Lifecycle.State.RESUMED),
                    isKeyguardLocked = keyguardManager?.isKeyguardLocked == true,
                    sessionState = services.session.snapshot.value?.state,
                )
                action.openRoute?.let { nav.open(it) }
                if (action.consumeRoute) onOpened()
                if (action.startPhoneMic) startPhoneMic()
                if (action.consumeStartSource) onStartSourceHandled()
            }
        } else {
            PrivacyScreen(onContinue = {
                passed = true
                act.run { services.data.updateSettings { copy(rationaleShown = true) } }
            })
        }
    }
}

/** 탭은 하나만 남기고 상태를 되살린다. 나머지는 쌓는다. */
private fun NavHostController.open(route: String) {
    if (Tab.entries.none { it.route == route }) {
        navigate(route) { launchSingleTop = true }
        return
    }
    navigate(route) {
        popUpTo(graph.findStartDestination().id) { saveState = true }
        launchSingleTop = true
        restoreState = true
    }
}

/** 고지를 본 뒤에만 묻는다. 거절해도 녹음은 되므로 결과는 보지 않는다. */
@Composable
private fun AskForNotifications() {
    val ask = rememberQuietPermission(Need.NOTIFICATIONS)
    LaunchedEffect(Unit) { ask() }
}

@Composable
private fun Main(ui: Ui, nav: NavHostController) {
    val entry by nav.currentBackStackEntryAsState()
    val route = entry?.destination?.route
    Messages(ui)
    CoreNotices(ui, route)
    // 답이 오는 동안 채팅 화면을 떠났다 와도 이어지도록 액티비티에 둔다.
    val chat = viewModel { ChatModel(ui.data) }

    val tabbed = Tab.entries.any { it.route == route }
    val adaptive = LocalWindowAdaptiveInfo.current
    val showRail = adaptive.widthClass != WidthClass.COMPACT
    val expandRail = adaptive.widthClass == WidthClass.EXPANDED
    val twoPane = adaptive.useTwoPane
    var historySelectedId by rememberSaveable { mutableStateOf<String?>(null) }
    var historySearchQuery by rememberSaveable { mutableStateOf("") }
    var settingsDetailRoute by rememberSaveable { mutableStateOf(Routes.PROCESSING) }
    var settingsDetailChosen by rememberSaveable { mutableStateOf(false) }
    var wasTwoPane by rememberSaveable { mutableStateOf(twoPane) }

    LaunchedEffect(twoPane, route, entry) {
        if (wasTwoPane == twoPane) return@LaunchedEffect
        when (val action = resolveHistoryFoldAction(wasTwoPane, twoPane, route, historySelectedId)) {
            is HistoryFoldAction.OpenDetail ->
                nav.navigate(Routes.conversation(action.conversationId, historySearchQuery)) { launchSingleTop = true }
            HistoryFoldAction.ReturnToTwoPane -> {
                val convId = entry?.arguments?.getString("id").orEmpty()
                val routeQuery = entry?.arguments?.getString(Routes.CONVERSATION_QUERY_ARG).orEmpty()
                if (convId.isNotBlank()) historySelectedId = convId
                if (routeQuery.isNotBlank() && historySearchQuery.isBlank()) historySearchQuery = routeQuery
                if (!nav.popBackStack(Routes.HISTORY, inclusive = false)) {
                    nav.open(Routes.HISTORY)
                }
            }
            HistoryFoldAction.None -> Unit
        }
        when (
            val action = resolveSettingsFoldAction(
                wasTwoPane = wasTwoPane,
                isTwoPane = twoPane,
                route = route,
                detailRoute = settingsDetailRoute,
                detailChosen = settingsDetailChosen,
            )
        ) {
            is SettingsFoldAction.OpenDetail ->
                nav.navigate(action.route) { launchSingleTop = true }
            SettingsFoldAction.ReturnToTwoPane -> {
                if (route != null) {
                    settingsDetailRoute = resolveSettingsRoute(route, entry?.arguments?.getString("filter"))
                    settingsDetailChosen = true
                }
                if (!nav.popBackStack(Routes.SETTINGS, inclusive = false)) {
                    nav.open(Routes.SETTINGS)
                }
            }
            SettingsFoldAction.None -> Unit
        }
        wasTwoPane = twoPane
    }

    val fade = MaterialTheme.motionScheme.defaultEffectsSpec<Float>()
    Scaffold(
        bottomBar = { if (tabbed && !showRail) TabBar(route, ui.go) },
        contentWindowInsets = WindowInsets(0),
    ) { padding ->
        Row(Modifier.padding(padding).consumeWindowInsets(padding)) {
            if (tabbed && showRail) TabRail(route, expanded = expandRail, go = ui.go)
            val beside = if (tabbed && showRail) RailInsets.only(WindowInsetsSides.Start) else WindowInsets(0)
            NavHost(
                nav, Routes.LIVE, Modifier.weight(1f).consumeWindowInsets(beside),
                enterTransition = { fadeIn(fade) },
                exitTransition = { fadeOut(fade) },
            ) {
                composable(Routes.LIVE) { LiveScreen() }
                composable(Routes.HISTORY) {
                    HistoryScreen(
                        selectedConversationId = historySelectedId,
                        searchQuery = historySearchQuery,
                        onSearchQueryChange = { historySearchQuery = it },
                        onSelectConversation = { historySelectedId = it },
                    )
                }
                composable(Routes.MEMORIES) { MemoriesScreen() }
                composable(Routes.TASKS) { TasksScreen() }
                composable(Routes.SETTINGS) {
                    SettingsScreen(
                        selectedDetailRoute = settingsDetailRoute,
                        onSelectDetailRoute = { next ->
                            settingsDetailRoute = next
                            settingsDetailChosen = true
                        },
                    )
                }
                composable(
                    Routes.CONVERSATION,
                    arguments = listOf(
                        navArgument("id") { type = NavType.StringType },
                        navArgument(Routes.CONVERSATION_QUERY_ARG) {
                            type = NavType.StringType
                            defaultValue = ""
                            nullable = true
                        },
                    ),
                ) { backStackEntry ->
                    val convId = backStackEntry.arguments?.getString("id").orEmpty()
                    val initialQuery = backStackEntry.arguments?.getString(Routes.CONVERSATION_QUERY_ARG).orEmpty()
                    val closeConversation = {
                        if (historySelectedId == convId) historySelectedId = null
                        ui.back()
                    }
                    val detailUi = remember(ui, closeConversation) {
                        Ui(ui.services, ui.act, ui.snackbar, ui.go, closeConversation)
                    }
                    BackHandler { closeConversation() }
                    CompositionLocalProvider(LocalUi provides detailUi) {
                        ConversationScreen(
                            id = convId,
                            initialSearchQuery = initialQuery,
                            onDeleted = closeConversation,
                        )
                    }
                }
                composable(Routes.CHAT) { ChatScreen(chat) }
                composable(Routes.STATS) { StatsScreen() }
                composable(Routes.DEVICE) { DeviceScreen() }
                composable(Routes.BUTTON_SETTINGS) { ButtonSettingsScreen() }
                composable(Routes.SD_CARD) { SdCardScreen() }
                composable(Routes.PROCESSING) { ProcessingScreen() }
                composable(Routes.CLOUD_MODELS) { CloudModelsScreen() }
                composable(Routes.SERVERS) { ServersScreen() }
                composable(Routes.SPEAKERS) { SpeakersScreen() }
                composable(Routes.CALENDAR_SETTINGS) { CalendarSettingsScreen() }
                composable(Routes.REPLACEMENTS) { ReplacementsScreen() }
                composable(Routes.MODELS) { ModelsScreen() }
                composable(Routes.MODELS_FILTERED) {
                    ModelsScreen(initialFilter = ModelFilter.fromRouteArg(it.arguments?.getString("filter")))
                }
                composable(Routes.NOTES) { NotesScreen() }
                composable(Routes.MCP) { McpScreen() }
                composable(Routes.QUEUE) { QueueScreen() }
                composable(Routes.AUDIO_TEST) { AudioTestScreen() }
                composable(Routes.BATTERY) { BatteryScreen() }
                composable(Routes.PERMISSIONS) { PermissionsScreen() }
                composable(Routes.PRIVACY) { PrivacyScreen() }
                composable(Routes.ABOUT) { AboutScreen() }
            }
        }
    }
    QuestionOverlay(ui)
}

private val RailInsets @Composable get() = WindowInsets.systemBars.union(WindowInsets.displayCutout)

/** 다섯 칸에 이름이 들어가야 한다. */
@Composable
private fun TabBar(route: String?, go: (String) -> Unit) = CappedText {
    ShortNavigationBar {
        for (tab in Tab.entries) {
            ShortNavigationBarItem(
                tab.route == route, { go(tab.route) }, { AppIcon(tab.icon, null) }, { TabLabel(tab) }, colors = tabColors(),
            )
        }
    }
}

@Composable
private fun TabRail(route: String?, expanded: Boolean, go: (String) -> Unit) = CappedText {
    val railState = rememberWideNavigationRailState(
        if (expanded) WideNavigationRailValue.Expanded else WideNavigationRailValue.Collapsed,
    )
    LaunchedEffect(expanded) {
        if (expanded) railState.expand() else railState.collapse()
    }
    WideNavigationRail(
        state = railState,
        windowInsets = RailInsets.only(WindowInsetsSides.Vertical + WindowInsetsSides.Start),
        contentPadding = PaddingValues(),
    ) {
        // 가로로 든 폰은 높이가 모자랄 수 있다. 레일은 스스로 스크롤하지 않는다.
        Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(Space.xs)) {
            for (tab in Tab.entries) {
                WideNavigationRailItem(
                    tab.route == route, { go(tab.route) }, { AppIcon(tab.icon, null) }, { TabLabel(tab) },
                    railExpanded = expanded,
                    colors = tabColors(),
                )
            }
        }
    }
}

/** 고른 탭의 이름이 나머지보다 흐려 보이지 않게 한다. */
@Composable
private fun tabColors() =
    ShortNavigationBarItemDefaults.colors().copy(selectedTextColorTopIconPosition = MaterialTheme.colorScheme.primary)

@Composable
private fun TabLabel(tab: Tab) = Text(stringResource(tab.label), maxLines = 1, overflow = TextOverflow.Ellipsis)

@Composable
private fun Messages(ui: Ui) {
    val resources by rememberUpdatedState(LocalResources.current)
    LaunchedEffect(ui.act) {
        // 새 결과는 앞의 것이 사라지기를 기다리지 않는다.
        ui.act.messages.receiveAsFlow().collectLatest { message ->
            val result = ui.snackbar.showSnackbar(
                message.text(resources),
                message.action?.let(resources::getString),
                duration = if (message.action == null) SnackbarDuration.Short else SnackbarDuration.Long,
            )
            if (result == SnackbarResult.ActionPerformed) message.onAction()
        }
    }
}

/** 코어가 알리는 일 중 화면을 가리지 않는 것. */
@Composable
private fun CoreNotices(ui: Ui, route: String?) {
    val current by rememberUpdatedState(route)
    LaunchedEffect(ui.data) {
        ui.data.events.collect { event ->
            when (event) {
                is Event.Notice -> ui.act.show(
                    when (event.notice) {
                        Notice.SAVING -> R.string.notice_saving
                        Notice.NOTHING_TO_SAVE -> R.string.notice_nothing_to_save
                        Notice.QUESTION_UNHEARD -> R.string.notice_question_unheard
                    },
                )
                is Event.Answer -> if (current != Routes.CHAT) {
                    ui.act.show(text(R.string.notice_answer), R.string.common_view) { ui.go(Routes.CHAT) }
                }
                is Event.AnswerFailed -> if (current != Routes.CHAT) {
                    ui.act.show(event.failure.problem().toText(), R.string.common_view) { ui.go(Routes.CHAT) }
                }
                else -> Unit
            }
        }
    }
}

/** 기기 버튼으로 질문하는 동안 어느 화면에서든 덮는다. 누르면 가린 화면을 다시 볼 수 있다. */
@Composable
private fun QuestionOverlay(ui: Ui) {
    val snapshot by ui.services.session.snapshot.collectAsStateWithLifecycle()
    val state = snapshot?.state
    var hidden by remember(state) { mutableStateOf(false) }
    if (hidden || (state != State.ASKING && state != State.ANSWERING)) return
    val asking = state == State.ASKING
    val scheme = MaterialTheme.colorScheme
    Surface(
        Modifier.fillMaxSize()
            .clickable(onClickLabel = stringResource(R.string.common_close)) { hidden = true }
            .semantics { liveRegion = LiveRegionMode.Polite },
        color = scheme.primaryContainer,
    ) {
        Column(
            Modifier.safeDrawingPadding().verticalScroll(rememberScrollState()).padding(Space.xl),
            verticalArrangement = Arrangement.spacedBy(Space.l, Alignment.CenterVertically),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            HeroIcon(R.drawable.ic_mic, scheme.primary, scheme.onPrimary)
            Text(
                stringResource(if (asking) R.string.overlay_asking else R.string.chat_thinking),
                style = MaterialTheme.typography.headlineSmall,
                textAlign = TextAlign.Center,
            )
            if (asking) Text(stringResource(R.string.overlay_hint), textAlign = TextAlign.Center)
        }
    }
}
