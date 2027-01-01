package org.libreomi.app.ui

import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlin.math.roundToInt
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.libreomi.app.R
import org.libreomi.app.device.DeviceLink
import org.libreomi.app.device.SdFailureReason
import org.libreomi.app.device.SdState
import org.libreomi.app.session.BUTTON_TOGGLE_SOURCE_OMI
import org.libreomi.app.session.BUTTON_TOGGLE_SOURCE_PHONE_MIC
import org.libreomi.app.session.parseButtonToggleSource
import uniffi.weft.ButtonAction
import uniffi.weft.DeviceStorage
import uniffi.weft.Settings
import uniffi.weft.Source
import uniffi.weft.State

@Composable
fun DeviceScreen() {
    val ui = LocalUi.current
    val controller = ui.services.device
    val device by controller.state.collectAsStateWithLifecycle()
    val sd by controller.sd.collectAsStateWithLifecycle()
    val overview by controller.overview.collectAsStateWithLifecycle()
    val settings by ui.data.settings.collectAsStateWithLifecycle()
    val info = device.info
    val checkedAt = overview.checkedAt
    if ((device.link != DeviceLink.CONNECTED || info == null) && checkedAt != null) {
        CardScreen(stringResource(R.string.device_settings)) {
            NoticeCard(
                R.drawable.ic_bluetooth_off,
                stringResource(R.string.device_not_connected),
                detail = stringResource(R.string.device_not_connected_hint),
            ) { TextAction(R.string.history_go_live) { ui.go(Routes.LIVE) } }
            Section(R.string.device_last_values) {
                Line(stringResource(R.string.device_checked), Clock(LocalResources.current).past(checkedAt))
                overview.battery?.let { Line(stringResource(R.string.device_battery), stringResource(R.string.percent, it)) }
                overview.storage?.let { StorageLine(it) }
            }
            Section(R.string.device_customize) {
                ButtonSettingsLine(settings)
            }
        }
        return
    }
    if (device.link != DeviceLink.CONNECTED || info == null) {
        Screen(stringResource(R.string.device_settings)) { padding ->
            Column(Modifier.padding(padding)) {
                Placeholder(
                    R.drawable.ic_bluetooth_off,
                    stringResource(R.string.device_not_connected),
                    stringResource(R.string.device_not_connected_hint),
                ) { MainButton(R.string.history_go_live) { ui.go(Routes.LIVE) } }
            }
        }
        return
    }
    CardScreen(stringResource(R.string.device_settings)) {
        Section(R.string.device_customize) {
            info.micGain?.let { gain ->
                LevelSlider(R.string.device_mic_gain, gain, 8, { gainText(it) }, controller::setMicGain) { set ->
                    Hint(stringResource(R.string.device_mic_gain_hint))
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(Space.s)) {
                        SideButton(R.string.device_gain_quiet) { set(2) }
                        SideButton(R.string.device_gain_normal) { set(4) }
                        SideButton(R.string.device_gain_high) { set(6) }
                    }
                }
            }
            info.ledBrightness?.let { brightness ->
                LevelSlider(
                    R.string.device_led, brightness, 100,
                    { stringResource(R.string.percent, it) },
                    controller::setLedBrightness,
                )
            }
            ButtonSettingsLine(settings)
        }
        Section(R.string.device_info) {
            Line(stringResource(R.string.device_name), device.name.ifBlank { stringResource(R.string.device_unknown) })
            Line(
                stringResource(R.string.device_battery),
                device.battery?.let { stringResource(R.string.percent, it) } ?: stringResource(R.string.common_unknown),
            )
            overview.storage?.let { StorageLine(it) { ui.go(Routes.SD_CARD) } }
            for ((label, value) in listOf(
                R.string.device_model to info.model,
                R.string.device_firmware to info.firmware,
                R.string.device_hardware to info.hardware,
                R.string.device_maker to info.manufacturer,
            )) {
                Line(stringResource(label), value.ifBlank { stringResource(R.string.common_unknown) })
            }
            Line(stringResource(R.string.device_mtu), info.mtu.toString())
        }
        Section(R.string.device_more) {
            if (sd != SdState.Unavailable) {
                Line(stringResource(R.string.sd_title), stringResource(R.string.sd_hint), onClick = { ui.go(Routes.SD_CARD) })
            }
            Line(stringResource(R.string.audio_title), stringResource(R.string.audio_hint), onClick = { ui.go(Routes.AUDIO_TEST) })
        }
        SideButton(R.string.device_disconnect, Modifier.fillMaxWidth()) { controller.disconnect() }
    }
}

/** 쓴 양과 남은 양. 옛 펌웨어는 남은 양을 모른다. */
@Composable
private fun StorageLine(storage: DeviceStorage, onClick: (() -> Unit)? = null) {
    val resources = LocalResources.current
    val used = resources.megabytes(storage.usedBytes.toLong())
    val free = storage.freeBytes?.let { resources.megabytes(it.toLong()) }
    val lines = listOfNotNull(
        if (free == null) {
            stringResource(R.string.storage_used, used)
        } else {
            stringResource(R.string.storage_used_free, used, free, resources.duration((storage.freeSeconds?.toLong() ?: 0) * 1000))
        },
        storage.pendingSeconds.takeIf { it > 0u }
            ?.let { stringResource(R.string.storage_pending, resources.duration(it.toLong() * 1000)) },
    )
    Line(stringResource(R.string.storage_title), lines.joinToString("\n"), onClick = onClick)
}

@Composable
private fun gainText(level: Int): String = when (level) {
    0 -> stringResource(R.string.device_gain_mute)
    8 -> stringResource(R.string.device_gain_max)
    else -> stringResource(R.string.device_gain_level, level)
}

/** 끄는 동안에는 200ms 쉴 때마다 쓰고, 기기가 거절하면 원래 값으로 돌린다. */
@Composable
private fun LevelSlider(
    title: Int,
    current: Int,
    max: Int,
    label: @Composable (Int) -> String,
    write: suspend (Int) -> Boolean,
    extra: @Composable (set: (Int) -> Unit) -> Unit = {},
) {
    val act = LocalUi.current.act
    val slider = remember(current) {
        SliderState(current.toFloat(), if (max <= 10) max - 1 else 0, 0f..max.toFloat())
    }
    var written by remember(current) { mutableStateOf(current) }
    val level = slider.value.roundToInt()
    LaunchedEffect(level) {
        if (level == written) return@LaunchedEffect
        delay(200)
        if (write(level)) {
            written = level
        } else {
            slider.value = written.toFloat()
            act.show(R.string.device_write_failed)
        }
    }
    Column(Modifier.padding(horizontal = Space.l, vertical = Space.m), Arrangement.spacedBy(Space.xs)) {
        val name = stringResource(title)
        Text(name, style = MaterialTheme.typography.titleMedium)
        Hint(label(level))
        Slider(slider, { slider.value = it }, modifier = Modifier.semantics { contentDescription = name })
        extra { slider.value = it.toFloat() }
    }
}

// --- Omi 버튼 -----------------------------------------------------------------

@Composable
internal fun ButtonSettingsLine(settings: Settings, icon: Int? = null, selected: Boolean = false) {
    val ui = LocalUi.current
    val resources = LocalResources.current
    Line(
        stringResource(R.string.button_title),
        buttonSummaryText(resources, settings),
        icon = icon,
        selected = selected,
        onClick = { ui.go(Routes.BUTTON_SETTINGS) },
    )
}

@Composable
fun ButtonSettingsScreen() {
    val ui = LocalUi.current
    val settings by ui.data.settings.collectAsStateWithLifecycle()
    val options = ButtonAction.entries.map { it to stringResource(it.label()) }
    val descriptions = ButtonAction.entries.associateWith { stringResource(it.description()) }
    val toggleSource = parseButtonToggleSource(settings.buttonToggleSource)
    fun save(change: Settings.() -> Settings) {
        ui.act.run { ui.data.updateSettings(change) }
    }
    CardScreen(stringResource(R.string.button_title)) {
        Section(R.string.button_gestures, R.string.button_body) {
            ChoiceLine(
                title = stringResource(R.string.button_single_tap),
                value = settings.buttonSingleTap,
                options = options,
                optionDescriptions = descriptions::get,
            ) { action -> save { copy(buttonSingleTap = action) } }
            ChoiceLine(
                title = stringResource(R.string.button_double_tap),
                value = settings.buttonDoubleTap,
                options = options,
                optionDescriptions = descriptions::get,
            ) { action -> save { copy(buttonDoubleTap = action) } }
            Line(
                stringResource(R.string.button_long_press_title),
                stringResource(R.string.button_long_press_hint),
                R.drawable.ic_info,
            )
        }
        Section(R.string.button_toggle_source_section, R.string.button_toggle_source_independent_hint) {
            RadioLine(
                title = stringResource(R.string.source_omi),
                subtitle = stringResource(R.string.button_toggle_source_omi_hint),
                selected = toggleSource == Source.OMI,
            ) { save { copy(buttonToggleSource = BUTTON_TOGGLE_SOURCE_OMI) } }
            RadioLine(
                title = stringResource(R.string.source_phone),
                subtitle = stringResource(R.string.button_toggle_source_phone_hint),
                selected = toggleSource == Source.PHONE_MIC,
            ) { save { copy(buttonToggleSource = BUTTON_TOGGLE_SOURCE_PHONE_MIC) } }
            if (toggleSource == Source.PHONE_MIC) {
                Row(
                    Modifier.fillMaxWidth().padding(Space.l),
                    horizontalArrangement = Arrangement.spacedBy(Space.s),
                    verticalAlignment = Alignment.Top,
                ) {
                    AppIcon(R.drawable.ic_triangle_exclamation_point, null, tint = MaterialTheme.colorScheme.warn)
                    Hint(
                        stringResource(R.string.button_toggle_source_phone_bg_warning),
                        color = MaterialTheme.colorScheme.onSurface,
                    )
                }
            }
        }
        Section(R.string.button_defaults_section) {
            Line(
                stringResource(R.string.button_defaults_title),
                stringResource(R.string.button_reset_hint),
            )
            Actions {
                TextAction(
                    R.string.button_reset,
                    enabled = !settings.hasDefaultButtonActions(),
                ) {
                    ui.act.run(R.string.button_reset_done) { ui.data.updateSettings { resetButtonActions() } }
                }
            }
        }
    }
}

// --- SD 카드 ------------------------------------------------------------------

@Composable
fun SdCardScreen() {
    val ui = LocalUi.current
    val controller = ui.services.device
    val state by controller.sd.collectAsStateWithLifecycle()
    var clearing by rememberSaveable { mutableStateOf(false) }
    LaunchedEffect(Unit) { if (state !is SdState.Syncing) controller.checkSd() }
    CardScreen(stringResource(R.string.sd_title)) {
        when (val now = state) {
            SdState.Unavailable -> NoticeCard(R.drawable.ic_hard_drive_download, stringResource(R.string.sd_unavailable))
            SdState.Checking -> AppCard {
                Column(Modifier.padding(Space.l), Arrangement.spacedBy(Space.m)) {
                    Text(stringResource(R.string.sd_checking))
                    LinearProgressIndicator(Modifier.fillMaxWidth())
                }
            }
            SdState.Empty -> NoticeCard(R.drawable.ic_circle_check, stringResource(R.string.sd_empty), MaterialTheme.colorScheme.ok) {
                TextAction(R.string.sd_check) { controller.checkSd() }
            }
            is SdState.Pending -> AppCard {
                Column(Modifier.padding(Space.l), Arrangement.spacedBy(Space.m)) {
                    val resources = LocalResources.current
                    Text(
                        stringResource(R.string.sd_pending, resources.duration(now.seconds * 1000L), resources.megabytes(now.bytes)),
                        style = MaterialTheme.typography.titleMedium,
                    )
                    Hint(stringResource(R.string.sd_pending_hint))
                    MainButton(R.string.sd_start, Modifier.fillMaxWidth()) { controller.startSd() }
                }
            }
            is SdState.Syncing -> AppCard {
                Column(Modifier.padding(Space.l), Arrangement.spacedBy(Space.m)) {
                    val percent = (now.progress * 100).toInt().coerceIn(0, 100)
                    Text(stringResource(R.string.sd_syncing, percent), style = MaterialTheme.typography.titleMedium)
                    LinearProgressIndicator({ now.progress }, Modifier.fillMaxWidth())
                    now.secondsLeft?.let {
                        Hint(stringResource(R.string.sd_time_left, LocalResources.current.duration(it * 1000L)))
                    }
                    Hint(stringResource(R.string.sd_syncing_hint))
                    SideButton(R.string.common_cancel, Modifier.fillMaxWidth()) { controller.cancelSd() }
                }
            }
            SdState.Done -> NoticeCard(R.drawable.ic_circle_check, stringResource(R.string.sd_done), MaterialTheme.colorScheme.ok) {
                TextAction(R.string.queue_title) { ui.go(Routes.QUEUE) }
                TextAction(R.string.tab_history) { ui.go(Routes.HISTORY) }
            }
            is SdState.Failed -> NoticeCard(
                R.drawable.ic_triangle_exclamation_point,
                stringResource(now.reason.text()),
                MaterialTheme.colorScheme.error,
                stringResource(R.string.sd_failed_hint),
            ) { TextAction(R.string.common_retry) { controller.checkSd() } }
        }
        Hint(stringResource(R.string.sd_about))
        val reachable = when (val now = state) {
            SdState.Unavailable, SdState.Checking, is SdState.Syncing -> false
            is SdState.Failed -> now.reason != SdFailureReason.DISCONNECTED
            else -> true
        }
        if (reachable) TextAction(R.string.sd_clear, danger = true) { clearing = true }
    }
    if (clearing) {
        ConfirmDialog(
            stringResource(R.string.sd_clear_title),
            stringResource(R.string.sd_clear_body),
            R.string.sd_clear_confirm,
            onDismiss = { clearing = false },
        ) { controller.clearSd() }
    }
}

// --- 오디오 시험 --------------------------------------------------------------

private const val TEST_SECONDS = 3
private const val WAV_HEADER = 44
private const val SAMPLE_RATE = 16_000

/** 3초를 듣고 그대로 들려준다. 소리는 파일로 남기지 않는다. */
@Composable
fun AudioTestScreen() {
    val ui = LocalUi.current
    val device by ui.services.device.state.collectAsStateWithLifecycle()
    val snapshot by ui.services.session.snapshot.collectAsStateWithLifecycle()
    val scope = rememberCoroutineScope()
    var step by remember { mutableStateOf<Int?>(null) }
    var failed by remember { mutableStateOf(false) }

    fun test(source: Source) {
        scope.launch {
            failed = false
            step = R.string.audio_recording
            try {
                val wav = ui.services.session.recordTest(source, TEST_SECONDS)
                if (wav == null || wav.size <= WAV_HEADER) {
                    failed = true
                } else {
                    step = R.string.audio_playing
                    play(wav)
                }
            } finally {
                step = null
            }
        }
    }
    val phone = rememberPermission(Need.MICROPHONE) { test(Source.PHONE_MIC) }
    val busy = step != null
    CardScreen(stringResource(R.string.audio_title)) {
        Hint(stringResource(R.string.audio_body))
        if (snapshot != null && snapshot?.state != State.IDLE) Hint(stringResource(R.string.audio_while_listening), color = MaterialTheme.colorScheme.warn)
        MainButton(R.string.audio_test_phone, Modifier.fillMaxWidth(), !busy, phone)
        SideButton(R.string.audio_test_omi, Modifier.fillMaxWidth(), !busy && device.link == DeviceLink.CONNECTED) {
            test(Source.OMI)
        }
        if (device.link != DeviceLink.CONNECTED) Hint(stringResource(R.string.audio_omi_needs_connection))
        step?.let {
            Text(stringResource(it))
            LinearProgressIndicator(Modifier.fillMaxWidth())
        }
        if (failed) {
            NoticeCard(R.drawable.ic_triangle_exclamation_point, stringResource(R.string.audio_failed), MaterialTheme.colorScheme.error)
        }
    }
}

private suspend fun play(wav: ByteArray) = withContext(Dispatchers.IO) {
    val size = wav.size - WAV_HEADER
    val track = AudioTrack.Builder()
        .setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).build())
        .setAudioFormat(
            AudioFormat.Builder().setSampleRate(SAMPLE_RATE).setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                .setChannelMask(AudioFormat.CHANNEL_OUT_MONO).build(),
        )
        .setTransferMode(AudioTrack.MODE_STATIC)
        .setBufferSizeInBytes(size)
        .build()
    try {
        track.write(wav, WAV_HEADER, size)
        track.play()
        delay(size * 1000L / (SAMPLE_RATE * 2) + 200)
    } finally {
        track.release()
    }
}
