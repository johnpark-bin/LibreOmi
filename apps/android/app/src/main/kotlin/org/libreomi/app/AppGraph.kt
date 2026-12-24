package org.libreomi.app

import android.content.Context
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import org.libreomi.app.device.DeviceController
import org.libreomi.app.device.NoDevice
import org.libreomi.app.inference.LocalInference
import org.libreomi.app.inference.ModelDownloads
import org.libreomi.app.inference.ModelManager
import org.libreomi.app.platform.AndroidLog
import org.libreomi.app.platform.KeystoreSecrets
import org.libreomi.app.platform.SafVault
import org.libreomi.app.session.NoSession
import org.libreomi.app.session.SessionController
import uniffi.libreomi.Core
import uniffi.libreomi.OnDevice

/** 앱에 하나씩만 있는 것들. 화면과 서비스는 여기서 꺼내 쓴다. */
class AppGraph(val context: Context) {
    /** 프로세스와 함께 끝나는 일. */
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    private val events = CoreEvents()
    val vault = SafVault(context)

    val models: ModelManager = ModelDownloads(context, scope) { this.core.retryJobs() }
    private val inference: OnDevice = LocalInference(context, scope)

    val core: Core = Core.open(
        context.filesDir.resolve("core").apply { mkdirs() }.path,
        KeystoreSecrets(context),
        vault,
        inference,
        events,
        AndroidLog,
    )
    val data = AppData(core, events, scope)

    val device: DeviceController = NoDevice
    val session: SessionController = NoSession

    /** 화면이 없어도 해야 하는 일을 시작한다. */
    fun start() {
        vault.follow(data.settings, scope)
    }
}
