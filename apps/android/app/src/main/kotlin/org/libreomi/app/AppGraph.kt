package org.libreomi.app

import android.app.Application
import android.net.ConnectivityManager
import android.net.Network
import android.util.Log
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.libreomi.app.device.BleController
import org.libreomi.app.device.DeviceAlerts
import org.libreomi.app.device.DeviceController
import org.libreomi.app.device.SilenceAlert
import org.libreomi.app.inference.CATALOG
import org.libreomi.app.inference.DiarizationCoordinator
import org.libreomi.app.inference.LocalInference
import org.libreomi.app.inference.ModelDownloads
import org.libreomi.app.inference.ModelManager
import org.libreomi.app.inference.ModelState
import org.libreomi.app.inference.NEMOTRON_MODEL_ID
import org.libreomi.app.inference.modelRoot
import org.libreomi.app.platform.AndroidLog
import org.libreomi.app.platform.AppForeground
import org.libreomi.app.platform.AppLanguage
import org.libreomi.app.platform.KeystoreSecrets
import org.libreomi.app.platform.McpServer
import org.libreomi.app.platform.McpService
import org.libreomi.app.platform.Notifications
import org.libreomi.app.platform.Reminders
import org.libreomi.app.platform.SafVault
import org.libreomi.app.platform.loadAndroidCaDers
import org.libreomi.app.platform.sweepCoreRecordings
import org.libreomi.app.session.Recorder
import org.libreomi.app.session.SessionController
import org.libreomi.app.ui.effectiveOnDeviceSttId
import org.libreomi.app.widget.StatusWidgets
import uniffi.weft.Core
import uniffi.weft.CoreException
import uniffi.weft.OnDevice
import uniffi.weft.setExtraCaDers

/** 앱에 하나씩만 있는 것들. 화면과 서비스는 여기서 꺼내 쓴다. */
class AppGraph(val context: Application) {
    /** 프로세스와 함께 끝나는 일. */
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    private val events = CoreEvents()
    val vault = SafVault(context)

    val models: ModelManager = ModelDownloads(context, scope) { this.core.retryJobs() }
    private val localInference = LocalInference(context, scope)
    private val inference: OnDevice = localInference

    // 워커 스레드를 여는 Core.open()보다 먼저 AndroidCAStore(user:*/system:*)를 등록해 콜드 스타트 레이스를 막는다.
    private val initialCaSync: Unit = run {
        setExtraCaDers(loadAndroidCaDers())
    }

    val core: Core = Core.open(
        context.filesDir.resolve("core").apply { mkdirs() }.path,
        KeystoreSecrets(context),
        vault,
        inference,
        events,
        AndroidLog,
    ).also {
        it.setTinyasrDir(modelRoot(context).absolutePath)
    }
    val data = AppData(core, events, scope).also { appData ->
        localInference.runtimeSettings = { appData.settings.value }
    }
    internal val diarization = DiarizationCoordinator(core, localInference, { data.settings.value }).also {
        core.setPostDiarizer(it)
    }

    val language = AppLanguage(context, data)
    val foreground = AppForeground(context).visible
    val notifications = Notifications(context, data)
    val reminders = Reminders(context, data, notifications)

    val silence = SilenceAlert(context, data, notifications, scope)

    private val ble = BleController(context, core, data, scope, silence::heard)
    val device: DeviceController = ble
    val session: SessionController = Recorder(
        context = context,
        core = core,
        data = data,
        device = ble,
        notifications = notifications,
        foreground = foreground,
        scope = scope,
        onSessionEnded = { cid -> scope.launch { diarization.rediarizeAfterSession(cid) } },
    )
    val mcp = McpServer(context, data)
    val widgets = StatusWidgets(context, data, session, device)

    /** 저장한 기기를 기다리기 시작한다. */
    fun resumeDevice() = ble.resume()

    /** 화면이 없어도 해야 하는 일을 시작한다. */
    fun start() {
        vault.follow(data.settings, scope)
        // 빈 onDeviceSttModel은 기존 Nemotron 설치자만 하위 호환으로 유지하고 신규 설치는 TinyASR로 고정해 코어 라우팅과 UI를 맞춘다.
        scope.launch {
            if (data.settings.value.onDeviceSttModel.isBlank()) {
                val hasLegacyNemotron = withContext(Dispatchers.IO) {
                    CATALOG.find { it.id == NEMOTRON_MODEL_ID }?.installedIn(modelRoot(context)) != null
                }
                val defaultStt = effectiveOnDeviceSttId(
                    platformModels = CATALOG.map { it.info },
                    id = "",
                    states = if (hasLegacyNemotron) mapOf(NEMOTRON_MODEL_ID to ModelState.Ready) else emptyMap(),
                )
                data.updateSettings {
                    if (onDeviceSttModel.isBlank()) copy(onDeviceSttModel = defaultStt) else this
                }
            }
        }
        scope.launch { language.follow() }
        scope.launch { notifications.followLanguage() }
        scope.launch { reminders.follow() }
        scope.launch { widgets.follow() }
        scope.launch { silence.follow() }
        scope.launch { mcp.follow() }
        scope.launch {
            // 뒤에서 막혔으면 앱이 앞으로 올 때 다시 띄운다. 언어가 바뀌면 알림을 다시 쓴다.
            combine(data.settings, foreground) { it, visible -> Triple(it.mcpEnabled, it.appLanguage, visible) }
                .distinctUntilChanged()
                .collect { (on) -> McpService.set(context, on) }
        }
        scope.launch {
            // 기기를 잊으면 꺼 둘 것이 없다. 언어가 바뀌면 다시 쓴다.
            combine(session.paused, data.settings) { paused, it -> (paused && it.savedDeviceId.isNotEmpty()) to it.appLanguage }
                .distinctUntilChanged()
                .collect { (paused, _) -> if (paused) notifications.paused() else notifications.clearPaused() }
        }
        scope.launch {
            foreground.collect { visible ->
                if (!visible) return@collect
                // 앱 복귀 시 기기 설정에서 추가·삭제된 MDM/사용자 CA를 재동기화한다(빈 목록 포함).
                withContext(Dispatchers.IO) {
                    setExtraCaDers(loadAndroidCaDers())
                }
                notifications.clearSeen()
                val policy = data.settings.value.audioRetention
                val recordingsDir = context.filesDir.resolve("core/recordings")
                withContext(Dispatchers.IO) {
                    val removed = sweepCoreRecordings(
                        core,
                        recordingsDir,
                        policy,
                        onSkipped = { e ->
                            Log.w(AndroidLog.TAG, "task=audio.sweep result=skipped error=${e.javaClass.simpleName}")
                        },
                    )
                    if (removed > 0) {
                        Log.i(AndroidLog.TAG, "task=audio.sweep result=ok removed=$removed policy=$policy")
                    }
                }
            }
        }
        scope.launch { DeviceAlerts(data, notifications, foreground).follow(device.state) }
        scope.launch {
            // 알람이나 재부팅으로 깨어났을 때는 기기에 붙지 않는다. 사용자가 앱을 열면 시작한다.
            // 앱을 갱신한 뒤에는 ReminderReceiver가 곧바로 잇는다.
            foreground.first { it }
            resumeDevice()
        }
        context.getSystemService(ConnectivityManager::class.java).registerDefaultNetworkCallback(
            object : ConnectivityManager.NetworkCallback() {
                override fun onAvailable(network: Network) {
                    scope.launch {
                        try {
                            data.io { networkAvailable() }
                        } catch (e: CoreException) {
                            Log.w(AndroidLog.TAG, "task=network.available result=failed error=${e.javaClass.simpleName}")
                        }
                    }
                }
            },
        )
    }
}
