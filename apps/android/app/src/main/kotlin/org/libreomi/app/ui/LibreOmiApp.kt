package org.libreomi.app.ui

import androidx.annotation.StringRes
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.History
import androidx.compose.material.icons.filled.Lightbulb
import androidx.compose.material.icons.filled.Mic
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import androidx.navigation.NavGraph.Companion.findStartDestination
import androidx.navigation.NavHostController
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.receiveAsFlow
import org.libreomi.app.R
import uniffi.libreomi.Event
import uniffi.libreomi.Notice
import uniffi.libreomi.State

object Routes {
    const val LIVE = "live"
    const val HISTORY = "history"
    const val MEMORIES = "memories"
    const val TASKS = "tasks"
    const val SETTINGS = "settings"
    const val CONVERSATION = "conversation/{id}"
    const val CHAT = "chat"
    const val STATS = "stats"
    const val DEVICE = "device"
    const val SD_CARD = "sd"
    const val PROCESSING = "processing"
    const val MODELS = "models"
    const val NOTES = "notes"
    const val QUEUE = "queue"
    const val AUDIO_TEST = "audio-test"
    const val BATTERY = "battery"
    const val PRIVACY = "privacy"

    fun conversation(id: String) = "conversation/$id"
}

private enum class Tab(val route: String, @param:StringRes val label: Int, val icon: ImageVector) {
    LIVE(Routes.LIVE, R.string.tab_live, Icons.Default.Mic),
    HISTORY(Routes.HISTORY, R.string.tab_history, Icons.Default.History),
    MEMORIES(Routes.MEMORIES, R.string.tab_memories, Icons.Default.Lightbulb),
    TASKS(Routes.TASKS, R.string.tab_tasks, Icons.Default.CheckCircle),
    SETTINGS(Routes.SETTINGS, R.string.tab_settings, Icons.Default.Settings),
}

@Composable
fun LibreOmiApp(services: Services) = LibreOmiTheme {
    val nav = rememberNavController()
    val act = viewModel { Act() }
    val snackbar = remember { SnackbarHostState() }
    val ui = remember(services, act, nav) {
        Ui(services, act, snackbar, { nav.open(it) }, { nav.popBackStack() })
    }
    val settings by services.data.settings.collectAsStateWithLifecycle()
    CompositionLocalProvider(LocalUi provides ui) {
        // 저장에 실패해도 이번 실행에서는 넘어간다.
        var passed by rememberSaveable { mutableStateOf(false) }
        if (settings.rationaleShown || passed) {
            AskForNotifications()
            Main(ui, nav)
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

    Scaffold(
        bottomBar = { if (Tab.entries.any { it.route == route }) TabBar(route, ui.go) },
        contentWindowInsets = WindowInsets(0),
    ) { padding ->
        NavHost(nav, Routes.LIVE, Modifier.padding(padding).consumeWindowInsets(padding)) {
            composable(Routes.LIVE) { LiveScreen() }
            composable(Routes.HISTORY) { HistoryScreen() }
            composable(Routes.MEMORIES) { MemoriesScreen() }
            composable(Routes.TASKS) { TasksScreen() }
            composable(Routes.SETTINGS) { SettingsScreen() }
            composable(Routes.CONVERSATION) { ConversationScreen(it.arguments?.getString("id").orEmpty()) }
            composable(Routes.CHAT) { ChatScreen(chat) }
            composable(Routes.STATS) { StatsScreen() }
            composable(Routes.DEVICE) { DeviceScreen() }
            composable(Routes.SD_CARD) { SdCardScreen() }
            composable(Routes.PROCESSING) { ProcessingScreen() }
            composable(Routes.MODELS) { ModelsScreen() }
            composable(Routes.NOTES) { NotesScreen() }
            composable(Routes.QUEUE) { QueueScreen() }
            composable(Routes.AUDIO_TEST) { AudioTestScreen() }
            composable(Routes.BATTERY) { BatteryScreen() }
            composable(Routes.PRIVACY) { PrivacyScreen() }
        }
    }
    QuestionOverlay(ui)
}

@Composable
private fun TabBar(route: String?, go: (String) -> Unit) {
    val density = LocalDensity.current
    // 다섯 칸에 이름이 들어가야 한다. 큰 글자에서는 아이콘과 이름의 자리를 지킬 만큼만 키운다.
    val capped = Density(density.density, density.fontScale.coerceAtMost(1.3f))
    CompositionLocalProvider(LocalDensity provides capped) {
        NavigationBar(containerColor = MaterialTheme.colorScheme.surfaceContainer) {
            for (tab in Tab.entries) {
                NavigationBarItem(
                    selected = tab.route == route,
                    onClick = { go(tab.route) },
                    icon = { Icon(tab.icon, null) },
                    label = { Text(stringResource(tab.label), maxLines = 1, overflow = TextOverflow.Ellipsis) },
                )
            }
        }
    }
}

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
    Box(
        Modifier.fillMaxSize().background(Color.Black.copy(alpha = 0.7f))
            .clickable(onClickLabel = stringResource(R.string.common_close)) { hidden = true }
            .semantics { liveRegion = LiveRegionMode.Polite },
        contentAlignment = Alignment.Center,
    ) {
        Column(
            Modifier.padding(32.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Box(
                Modifier.size(96.dp).background(MaterialTheme.colorScheme.primaryContainer, CircleShape),
                contentAlignment = Alignment.Center,
            ) { Icon(Icons.Default.Mic, null, Modifier.size(48.dp), tint = Color.White) }
            Text(
                stringResource(if (asking) R.string.overlay_asking else R.string.chat_thinking),
                color = Color.White,
                style = MaterialTheme.typography.headlineSmall,
            )
            if (asking) Text(stringResource(R.string.overlay_hint), color = Color.White, textAlign = TextAlign.Center)
        }
    }
}
