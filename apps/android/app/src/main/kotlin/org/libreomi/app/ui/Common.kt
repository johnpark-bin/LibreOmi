package org.libreomi.app.ui

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS
import androidx.annotation.StringRes
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.ErrorOutline
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CenterAlignedTopAppBar
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SwipeToDismissBox
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberSwipeToDismissBoxState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.compose.viewModel
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.onStart
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch
import org.libreomi.app.AppData
import org.libreomi.app.R
import org.libreomi.app.device.DeviceController
import org.libreomi.app.inference.ModelManager
import org.libreomi.app.platform.SafVault
import org.libreomi.app.session.SessionController
import uniffi.libreomi.CoreException

/** 화면이 쓰는 앱의 부분. 디버그 대역과 시험은 이것만 바꿔 끼운다. */
class Services(
    val data: AppData,
    val device: DeviceController,
    val session: SessionController,
    val models: ModelManager,
    val vault: SafVault,
)

/** 어느 화면에서나 쓰는 것. */
class Ui(
    val services: Services,
    val act: Act,
    val snackbar: SnackbarHostState,
    val go: (String) -> Unit,
    val back: () -> Unit,
) {
    val data get() = services.data
}

val LocalUi = staticCompositionLocalOf<Ui> { error("LibreOmiApp 안에서만 쓴다") }

// --- 동작과 결과 --------------------------------------------------------------

class Message(val text: UiText, @param:StringRes val action: Int? = null, val onAction: () -> Unit = {})

/** 사용자의 조작을 화면을 떠나도 끝까지 하고, 결과나 실패를 스낵바로 알린다. */
class Act : ViewModel() {
    val messages = Channel<Message>(Channel.BUFFERED)

    fun show(text: UiText, @StringRes action: Int? = null, onAction: () -> Unit = {}) {
        messages.trySend(Message(text, action, onAction))
    }

    fun show(@StringRes id: Int) = show(text(id))

    fun run(@StringRes done: Int? = null, block: suspend () -> Unit) = viewModelScope.launch {
        try {
            block()
            done?.let(::show)
        } catch (e: CoreException) {
            show(e.problem().toText())
        }
    }
}

// --- 읽기 ---------------------------------------------------------------------

sealed interface Load<out T> {
    data object Loading : Load<Nothing>
    data class Ready<T>(val value: T) : Load<T>
    data class Failed(val problem: Problem) : Load<Nothing>
}

/** 코어에서 읽은 값 하나. 화면마다 ViewModel을 따로 만들지 않는다. */
@OptIn(ExperimentalCoroutinesApi::class)
class LoadModel<T>(source: Flow<T>) : ViewModel() {
    private val tries = MutableStateFlow(0)
    val state: StateFlow<Load<T>> = tries.flatMapLatest { n ->
        source.map<T, Load<T>> { Load.Ready(it) }
            .onStart { if (n > 0) emit(Load.Loading) }
            .catch { emit(Load.Failed((it as? CoreException ?: throw it).problem())) }
    }.stateIn(viewModelScope, SharingStarted.WhileSubscribed(5_000), Load.Loading)

    fun retry() {
        tries.value++
    }
}

@Composable
inline fun <reified T> rememberLoad(key: String, crossinline source: () -> Flow<T>): LoadModel<T> =
    viewModel(key = key) { LoadModel(source()) }

/** 아직 못 읽었거나 실패했으면 null. 실패를 보일 필요가 없는 곁가지 값에만 쓴다. */
@Composable
fun <T> LoadModel<T>.valueOrNull(): T? {
    val load by state.collectAsStateWithLifecycle()
    return (load as? Load.Ready)?.value
}

@Composable
fun <T> LoadContent(model: LoadModel<T>, content: @Composable (T) -> Unit) {
    val load by model.state.collectAsStateWithLifecycle()
    when (val now = load) {
        Load.Loading -> Busy()
        is Load.Failed -> Placeholder(
            icon = Icons.Default.ErrorOutline,
            title = stringResource(R.string.common_load_failed),
            body = LocalResources.current.run(now.problem.toText()),
        ) { MainButton(R.string.common_retry) { model.retry() } }
        is Load.Ready -> content(now.value)
    }
}

@Composable
fun Busy(modifier: Modifier = Modifier) {
    val label = stringResource(R.string.common_loading)
    Box(modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
        CircularProgressIndicator(Modifier.semantics { contentDescription = label })
    }
}

/** 비어 있음과 읽기 실패: 아이콘, 제목, 다음 행동. */
@Composable
fun Placeholder(icon: ImageVector, title: String, body: String, action: (@Composable () -> Unit)? = null) {
    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(32.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.CenterVertically),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Icon(icon, null, Modifier.size(56.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(title, style = MaterialTheme.typography.titleLarge, textAlign = TextAlign.Center)
        Text(body, color = MaterialTheme.colorScheme.onSurfaceVariant, textAlign = TextAlign.Center)
        action?.invoke()
    }
}

// --- 틀 -----------------------------------------------------------------------

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun Screen(
    title: String,
    /** 하단 탭의 화면이면 false. */
    canGoBack: Boolean = true,
    actions: @Composable RowScope.() -> Unit = {},
    navigation: (@Composable () -> Unit)? = null,
    floating: @Composable () -> Unit = {},
    /** 아래에 붙는 주 동작. 스낵바가 가리지 않는다. */
    bottom: (@Composable () -> Unit)? = null,
    content: @Composable (PaddingValues) -> Unit,
) {
    val ui = LocalUi.current
    Scaffold(
        topBar = {
            CenterAlignedTopAppBar(
                title = { Text(title, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                navigationIcon = {
                    when {
                        navigation != null -> navigation()
                        canGoBack -> IconAction(Icons.AutoMirrored.Filled.ArrowBack, R.string.common_back, onClick = ui.back)
                    }
                },
                actions = actions,
            )
        },
        bottomBar = { bottom?.let { Box(Modifier.navigationBarsPadding().imePadding()) { it() } } },
        snackbarHost = { SnackbarHost(ui.snackbar, if (bottom == null) Modifier.imePadding() else Modifier) },
        floatingActionButton = floating,
        content = content,
    )
}

/** 카드가 세로로 쌓이는 화면. */
@Composable
fun CardScreen(title: String, canGoBack: Boolean = true, content: @Composable ColumnScope.() -> Unit) =
    Screen(title, canGoBack) { padding ->
        Column(
            Modifier.padding(padding).imePadding().fillMaxSize().verticalScroll(rememberScrollState())
                .padding(horizontal = 16.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
            content = content,
        )
    }

@Composable
fun AppCard(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) = Card(
    modifier.fillMaxWidth(),
    colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainer),
    border = BorderStroke(1.dp, Color.White.copy(alpha = 0.05f)),
    content = content,
)

/** 제목이 있는 카드. 설정의 절처럼 줄을 담는다. */
@Composable
fun Section(@StringRes title: Int, content: @Composable ColumnScope.() -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Heading(title)
        AppCard(content = content)
    }
}

@Composable
fun Heading(@StringRes title: Int, modifier: Modifier = Modifier) = Text(
    stringResource(title),
    modifier.padding(start = 4.dp, top = 8.dp).semantics { heading() },
    color = MaterialTheme.colorScheme.primary,
    style = MaterialTheme.typography.titleSmall,
)

/** 이유와 다음 행동이 있는 카드. */
@Composable
fun NoticeCard(
    icon: ImageVector,
    text: String,
    tint: Color = WarnColor,
    detail: String? = null,
    actions: (@Composable RowScope.() -> Unit)? = null,
) = AppCard {
    Row(
        Modifier.padding(start = 16.dp, end = 16.dp, top = 12.dp, bottom = if (actions == null) 12.dp else 0.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Icon(icon, null, tint = tint)
        Column {
            Text(text)
            if (!detail.isNullOrBlank()) Hint(detail)
        }
    }
    if (actions != null) Actions(actions)
}

/** 카드 아래 오른쪽에 붙는 글 버튼. 글자가 커지면 다음 줄로 넘어간다. */
@Composable
fun Actions(content: @Composable RowScope.() -> Unit) =
    FlowRow(Modifier.fillMaxWidth().padding(horizontal = 8.dp), Arrangement.End) { content() }

@Composable
fun Hint(text: String, modifier: Modifier = Modifier, color: Color = MaterialTheme.colorScheme.onSurfaceVariant) =
    Text(text, modifier, color = color, style = MaterialTheme.typography.bodyMedium)

// --- 줄 -----------------------------------------------------------------------

/** 제목과 설명이 있는 한 줄. 누를 수 있으면 화살표를 붙인다. */
@Composable
fun Line(
    title: String,
    subtitle: String? = null,
    enabled: Boolean = true,
    onClick: (() -> Unit)? = null,
    trailing: (@Composable () -> Unit)? = null,
) {
    val click = if (onClick == null) Modifier else Modifier.clickable(enabled, role = Role.Button, onClick = onClick)
    LineBody(title, subtitle, enabled, click, null, trailing ?: {
        if (onClick != null) {
            Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    })
}

@Composable
fun SwitchLine(title: String, subtitle: String?, checked: Boolean, onChange: (Boolean) -> Unit) =
    LineBody(title, subtitle, true, Modifier.toggleable(checked, role = Role.Switch, onValueChange = onChange), null) {
        Switch(checked, onCheckedChange = null)
    }

@Composable
fun RadioLine(title: String, subtitle: String?, selected: Boolean, enabled: Boolean = true, onClick: () -> Unit) =
    LineBody(
        title,
        subtitle,
        enabled,
        Modifier.selectable(selected, enabled, Role.RadioButton, onClick = onClick),
        leading = { RadioButton(selected, onClick = null, enabled = enabled) },
    ) {}

@Composable
private fun LineBody(
    title: String,
    subtitle: String?,
    enabled: Boolean,
    modifier: Modifier,
    leading: (@Composable () -> Unit)?,
    trailing: @Composable () -> Unit,
) = Row(
    modifier.fillMaxWidth().heightIn(min = 56.dp).padding(horizontal = 16.dp, vertical = 10.dp),
    horizontalArrangement = Arrangement.spacedBy(12.dp),
    verticalAlignment = Alignment.CenterVertically,
) {
    leading?.invoke()
    Column(Modifier.weight(1f)) {
        val scheme = MaterialTheme.colorScheme
        Text(title, color = if (enabled) scheme.onSurface else scheme.onSurface.copy(alpha = 0.5f))
        if (!subtitle.isNullOrBlank()) Hint(subtitle)
    }
    trailing()
}

/** 지금 값을 보이고, 누르면 고르는 대화상자를 연다. */
@Composable
fun <T> ChoiceLine(title: String, value: T, options: List<Pair<T, String>>, onPick: (T) -> Unit) {
    var open by rememberSaveable { mutableStateOf(false) }
    Line(title, options.find { it.first == value }?.second, onClick = { open = true })
    if (open) {
        AlertDialog(
            onDismissRequest = { open = false },
            title = { Text(title) },
            text = {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    for ((option, label) in options) {
                        RadioLine(label, null, option == value) {
                            open = false
                            onPick(option)
                        }
                    }
                }
            },
            confirmButton = { TextAction(R.string.common_cancel, onClick = { open = false }) },
        )
    }
}

// --- 버튼과 대화상자 ----------------------------------------------------------

@Composable
fun MainButton(@StringRes label: Int, modifier: Modifier = Modifier, enabled: Boolean = true, onClick: () -> Unit) =
    Button(
        onClick,
        modifier.heightIn(min = 48.dp),
        enabled,
        MaterialTheme.shapes.small,
        ButtonDefaults.buttonColors(
            containerColor = MaterialTheme.colorScheme.primaryContainer,
            contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
        ),
    ) { Text(stringResource(label), textAlign = TextAlign.Center) }

@Composable
fun SideButton(@StringRes label: Int, modifier: Modifier = Modifier, enabled: Boolean = true, onClick: () -> Unit) =
    OutlinedButton(
        onClick,
        modifier.heightIn(min = 48.dp),
        enabled,
        MaterialTheme.shapes.small,
        ButtonDefaults.outlinedButtonColors(contentColor = MaterialTheme.colorScheme.onSurface),
        border = BorderStroke(1.dp, MaterialTheme.colorScheme.run { if (enabled) outline else outlineVariant }),
    ) { Text(stringResource(label), textAlign = TextAlign.Center) }

@Composable
fun TextAction(@StringRes label: Int, danger: Boolean = false, enabled: Boolean = true, onClick: () -> Unit) {
    val color = if (danger) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.primary
    TextButton(onClick, Modifier.heightIn(min = 48.dp), enabled, colors = ButtonDefaults.textButtonColors(contentColor = color)) {
        Text(stringResource(label), textAlign = TextAlign.Center)
    }
}

@Composable
fun IconAction(icon: ImageVector, @StringRes label: Int, enabled: Boolean = true, onClick: () -> Unit) =
    IconButton(onClick, enabled = enabled) { Icon(icon, stringResource(label)) }

/** 왼쪽 취소, 오른쪽 실행. 되돌릴 수 없는 일이면 실행을 빨갛게 보인다. */
@Composable
fun ConfirmDialog(
    title: String,
    body: String,
    @StringRes confirm: Int,
    danger: Boolean = true,
    onDismiss: () -> Unit,
    onConfirm: () -> Unit,
) = AlertDialog(
    onDismissRequest = onDismiss,
    title = { Text(title) },
    text = { Text(body, Modifier.verticalScroll(rememberScrollState())) },
    dismissButton = { TextAction(R.string.common_cancel, onClick = onDismiss) },
    confirmButton = {
        TextAction(confirm, danger) {
            onDismiss()
            onConfirm()
        }
    },
)

/** 밀면 지울지 묻는다. 밀기를 쓸 수 없는 사용자를 위해 같은 동작의 버튼을 따로 둔다. */
@Composable
fun SwipeToDelete(onSwiped: () -> Unit, content: @Composable () -> Unit) {
    val state = rememberSwipeToDismissBoxState()
    val scope = rememberCoroutineScope()
    SwipeToDismissBox(
        state,
        enableDismissFromStartToEnd = false,
        onDismiss = {
            onSwiped()
            scope.launch { state.reset() }
        },
        backgroundContent = {
            Box(Modifier.fillMaxSize().padding(end = 24.dp), contentAlignment = Alignment.CenterEnd) {
                Icon(Icons.Default.Delete, null, tint = MaterialTheme.colorScheme.error)
            }
        },
    ) { content() }
}

fun Context.openAppSettings() {
    startActivity(Intent(ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", packageName, null)))
}
