package org.libreomi.app.ui

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBars
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.PlainTooltip
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SwipeToDismissBox
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TooltipAnchorPosition
import androidx.compose.material3.TooltipBox
import androidx.compose.material3.TooltipDefaults
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.contentColorFor
import androidx.compose.material3.rememberSwipeToDismissBoxState
import androidx.compose.material3.rememberTooltipState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.takeOrElse
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Density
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
import org.libreomi.app.platform.McpServer
import org.libreomi.app.platform.SafVault
import org.libreomi.app.session.SessionController
import uniffi.weft.CoreException

/** 화면이 쓰는 앱의 부분. 디버그 대역과 시험은 이것만 바꿔 끼운다. */
class Services(
    val data: AppData,
    val device: DeviceController,
    val session: SessionController,
    val models: ModelManager,
    val vault: SafVault,
    val mcp: McpServer,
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
            icon = R.drawable.ic_circle_exclamation_point,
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
fun Placeholder(@DrawableRes icon: Int, title: String, body: String, action: (@Composable () -> Unit)? = null) {
    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(Space.xl),
        verticalArrangement = Arrangement.spacedBy(Space.m, Alignment.CenterVertically),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        HeroIcon(icon)
        Text(title, style = MaterialTheme.typography.titleLarge, textAlign = TextAlign.Center)
        Text(body, color = MaterialTheme.colorScheme.onSurfaceVariant, textAlign = TextAlign.Center)
        action?.invoke()
    }
}

// --- 아이콘 -------------------------------------------------------------------

/** 앱의 모든 아이콘. Lucide를 옮긴 `R.drawable.ic_*`를 쓴다. */
@Composable
fun AppIcon(
    @DrawableRes icon: Int,
    description: String?,
    modifier: Modifier = Modifier,
    tint: Color = LocalContentColor.current,
) = Icon(painterResource(icon), description, modifier.size(Sizes.icon), tint)

/** 바탕이 있는 큰 아이콘. 옆에 늘 글이 있으므로 읽지 않는다. */
@Composable
fun HeroIcon(
    @DrawableRes icon: Int,
    container: Color = MaterialTheme.colorScheme.secondaryContainer,
    content: Color = MaterialTheme.colorScheme.onSecondaryContainer,
) = Box(Modifier.size(Sizes.hero).background(container, CircleShape), contentAlignment = Alignment.Center) {
    AppIcon(icon, null, Modifier.size(Sizes.iconLarge), content)
}

// --- 틀 -----------------------------------------------------------------------

/** 창이 넓으면 하단 탭 대신 옆 레일을 쓰고 단추를 나란히 놓는다. */
@Composable
fun isWideWindow(): Boolean = LocalWindowInfo.current.containerDpSize.width >= Sizes.wideWindow

/** 자리가 정해진 막대의 글자. 한 줄을 지킬 만큼만 커진다. */
@Composable
fun CappedText(content: @Composable () -> Unit) {
    val density = LocalDensity.current
    val capped = Density(density.density, density.fontScale.coerceAtMost(1.3f))
    CompositionLocalProvider(LocalDensity provides capped, content = content)
}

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
    val scroll = TopAppBarDefaults.pinnedScrollBehavior()
    val insets = WindowInsets.systemBars.union(WindowInsets.displayCutout)
    Scaffold(
        Modifier.nestedScroll(scroll.nestedScrollConnection),
        topBar = {
            TopAppBar(
                title = {
                    CappedText {
                        Text(
                            title,
                            Modifier.semantics { heading() },
                            style = MaterialTheme.typography.run { if (canGoBack) titleLarge else headlineSmall },
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                },
                navigationIcon = {
                    when {
                        navigation != null -> navigation()
                        canGoBack -> IconAction(R.drawable.ic_arrow_left, R.string.common_back, onClick = ui.back)
                    }
                },
                actions = actions,
                windowInsets = insets.only(WindowInsetsSides.Horizontal + WindowInsetsSides.Top),
                scrollBehavior = scroll,
            )
        },
        bottomBar = {
            bottom?.let {
                Box(
                    Modifier.fillMaxWidth().windowInsetsPadding(insets.only(WindowInsetsSides.Horizontal + WindowInsetsSides.Bottom))
                        .imePadding(),
                    contentAlignment = Alignment.Center,
                ) { Box(Modifier.widthIn(max = Sizes.content)) { it() } }
            }
        },
        snackbarHost = { SnackbarHost(ui.snackbar, if (bottom == null) Modifier.imePadding() else Modifier) },
        floatingActionButton = floating,
        contentWindowInsets = insets,
    ) { padding ->
        // 넓은 창에서는 내용을 가운데에 모은다.
        Box(Modifier.fillMaxSize(), contentAlignment = Alignment.TopCenter) {
            Box(Modifier.widthIn(max = Sizes.content).fillMaxSize()) { content(padding) }
        }
    }
}

/** 카드가 세로로 쌓이는 화면. */
@Composable
fun CardScreen(title: String, canGoBack: Boolean = true, content: @Composable ColumnScope.() -> Unit) =
    Screen(title, canGoBack) { padding ->
        Column(
            Modifier.padding(padding).imePadding().fillMaxSize().verticalScroll(rememberScrollState())
                .padding(horizontal = Space.l, vertical = Space.s),
            verticalArrangement = Arrangement.spacedBy(Space.m),
            content = content,
        )
    }

@Composable
fun AppCard(
    modifier: Modifier = Modifier,
    color: Color = MaterialTheme.colorScheme.surfaceContainer,
    content: @Composable ColumnScope.() -> Unit,
) = Card(
    modifier.fillMaxWidth(),
    MaterialTheme.shapes.large,
    CardDefaults.cardColors(containerColor = color, contentColor = contentColorFor(color).takeOrElse { LocalContentColor.current }),
    content = content,
)

/** 제목이 있는 묶음. 안에 든 것마다 바탕을 나누므로 줄 사이에 선을 긋지 않는다. */
@Composable
fun Section(@StringRes title: Int, @StringRes description: Int? = null, content: @Composable () -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(Space.s)) {
        Column(verticalArrangement = Arrangement.spacedBy(Space.xs)) {
            Heading(title)
            if (description != null) {
                Hint(stringResource(description), Modifier.padding(horizontal = Space.xs))
            }
        }
        Segments(content)
    }
}

/** 바로 아래의 것들을 세로로 쌓고 하나씩 바탕을 그린다. 묶음의 바깥 모서리만 둥글다. */
@Composable
private fun Segments(content: @Composable () -> Unit) {
    val color = MaterialTheme.colorScheme.surfaceContainer
    var rows by remember { mutableStateOf(emptyList<IntRange>()) }
    Layout(
        content,
        Modifier.fillMaxWidth().clip(MaterialTheme.shapes.large).drawBehind {
            val corner = CornerRadius(InnerCorner.toPx())
            for (row in rows) {
                drawRoundRect(color, Offset(0f, row.first.toFloat()), Size(size.width, (row.last - row.first).toFloat()), corner)
            }
        },
    ) { measurables, constraints ->
        val placed = measurables.map { it.measure(constraints.copy(minWidth = constraints.maxWidth, minHeight = 0)) }
        var y = 0
        val spans = placed.filter { it.height > 0 }.map { child ->
            (y..y + child.height).also { y += child.height + Space.hair.roundToPx() }
        }
        layout(constraints.maxWidth, spans.lastOrNull()?.last ?: 0) {
            rows = spans
            placed.filter { it.height > 0 }.forEachIndexed { index, child -> child.placeRelative(0, spans[index].first) }
        }
    }
}

@Composable
fun Heading(@StringRes title: Int, modifier: Modifier = Modifier) = Heading(stringResource(title), modifier)

@Composable
fun Heading(title: String, modifier: Modifier = Modifier) = Text(
    title,
    modifier.padding(start = Space.xs, top = Space.s).semantics { heading() },
    color = MaterialTheme.colorScheme.primary,
    style = MaterialTheme.typography.titleSmall,
)

/** 이유와 다음 행동이 있는 카드. */
@Composable
fun NoticeCard(
    @DrawableRes icon: Int,
    text: String,
    tint: Color = MaterialTheme.colorScheme.warn,
    detail: String? = null,
    actions: (@Composable RowScope.() -> Unit)? = null,
) = AppCard {
    Row(
        Modifier.padding(start = Space.l, end = Space.l, top = Space.m, bottom = if (actions == null) Space.m else Space.hair),
        horizontalArrangement = Arrangement.spacedBy(Space.m),
    ) {
        AppIcon(icon, null, tint = tint)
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
    FlowRow(Modifier.fillMaxWidth().padding(horizontal = Space.s), Arrangement.End) { content() }

@Composable
fun Hint(text: String, modifier: Modifier = Modifier, color: Color = MaterialTheme.colorScheme.onSurfaceVariant) =
    Text(text, modifier, color = color, style = MaterialTheme.typography.bodyMedium)

// --- 줄 -----------------------------------------------------------------------

/** 제목과 설명이 있는 한 줄. 누를 수 있으면 화살표를 붙인다. */
@Composable
fun Line(
    title: String,
    subtitle: String? = null,
    @DrawableRes icon: Int? = null,
    enabled: Boolean = true,
    onClick: (() -> Unit)? = null,
    trailing: (@Composable () -> Unit)? = null,
) {
    val click = if (onClick == null) Modifier else Modifier.clickable(enabled, role = Role.Button, onClick = onClick)
    val leading = icon?.let { @Composable { AppIcon(it, null, tint = MaterialTheme.colorScheme.primary) } }
    LineBody(title, subtitle, enabled, click, leading, trailing ?: {
        if (onClick != null) {
            AppIcon(R.drawable.ic_chevron_right, null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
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
    modifier.fillMaxWidth().heightIn(min = Sizes.line).padding(horizontal = Space.l, vertical = Space.m),
    horizontalArrangement = Arrangement.spacedBy(Space.l),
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
fun <T> ChoiceLine(
    title: String,
    value: T,
    options: List<Pair<T, String>>,
    @DrawableRes icon: Int? = null,
    onPick: (T) -> Unit,
) {
    var open by rememberSaveable { mutableStateOf(false) }
    Line(title, options.find { it.first == value }?.second, icon, onClick = { open = true })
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

/** 화면의 주 동작. 누르면 모서리가 눌린다. */
@Composable
fun MainButton(@StringRes label: Int, modifier: Modifier = Modifier, enabled: Boolean = true, onClick: () -> Unit) =
    Button(onClick, ButtonDefaults.shapes(), modifier.heightIn(min = Sizes.touch), enabled) { ButtonLabel(label) }

@Composable
fun SideButton(@StringRes label: Int, modifier: Modifier = Modifier, enabled: Boolean = true, onClick: () -> Unit) =
    FilledTonalButton(onClick, ButtonDefaults.shapes(), modifier.heightIn(min = Sizes.touch), enabled) { ButtonLabel(label) }

@Composable
fun ButtonLabel(@StringRes label: Int) = Text(stringResource(label), textAlign = TextAlign.Center)

@Composable
fun TextAction(@StringRes label: Int, danger: Boolean = false, enabled: Boolean = true, onClick: () -> Unit) {
    val color = if (danger) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.primary
    TextButton(onClick, Modifier.heightIn(min = Sizes.touch), enabled, colors = ButtonDefaults.textButtonColors(contentColor = color)) {
        Text(stringResource(label), textAlign = TextAlign.Center)
    }
}

/** 아이콘만 있는 버튼. 설명은 TalkBack이 읽고, 길게 누르면 보인다. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun IconAction(
    @DrawableRes icon: Int,
    @StringRes label: Int,
    enabled: Boolean = true,
    iconModifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    val name = stringResource(label)
    TooltipBox(
        TooltipDefaults.rememberTooltipPositionProvider(TooltipAnchorPosition.Below),
        tooltip = { PlainTooltip { Text(name) } },
        state = rememberTooltipState(),
    ) { IconButton(onClick, enabled = enabled) { AppIcon(icon, name, iconModifier) } }
}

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
            Box(Modifier.fillMaxSize().padding(end = Space.xl), contentAlignment = Alignment.CenterEnd) {
                AppIcon(R.drawable.ic_trash, null, tint = MaterialTheme.colorScheme.error)
            }
        },
    ) { content() }
}

fun Context.openAppSettings() {
    startActivity(Intent(ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", packageName, null)))
}
