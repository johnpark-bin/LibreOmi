package org.libreomi.app.session

import android.annotation.SuppressLint
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.IBinder
import android.os.PowerManager
import android.util.Log
import androidx.core.app.ServiceCompat
import kotlin.time.Duration.Companion.minutes
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import org.libreomi.app.App
import org.libreomi.app.device.SdFailureReason
import org.libreomi.app.device.SdState
import org.libreomi.app.platform.AndroidLog
import org.libreomi.app.platform.Notifications

/**
 * SD 녹음을 옮기는 동안 프로세스와 CPU를 붙들어 둔다. 기기는 보낸 만큼 지우므로 앱이 얼면 그 사이의 녹음을 잃는다.
 * 옮기기가 끝나면 스스로 내려간다.
 */
class SyncService : Service() {
    private val scope = CoroutineScope(Dispatchers.Main)
    private var wakeLock: PowerManager.WakeLock? = null
    private var following: Job? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val graph = (application as App).graph
        val ok = try {
            ServiceCompat.startForeground(
                this,
                Notifications.SYNC_ID,
                graph.notifications.sync(0f),
                ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE,
            )
            true
        } catch (e: RuntimeException) {
            Log.w(AndroidLog.TAG, "task=sdcard.service result=blocked error=${e.javaClass.simpleName}")
            false
        }
        if (ok) hold() else stopSelf()
        started?.complete(ok)
        if (ok && following == null) following = scope.launch { follow(graph.device.sd, graph.notifications) }
        return START_NOT_STICKY
    }

    private suspend fun follow(state: StateFlow<SdState>, notifications: Notifications): Unit =
        state.collectLatest {
            when (it) {
                is SdState.Syncing -> notifications.updateSync(it.progress)
                SdState.Checking -> Unit
                else -> {
                    // 끊겼으면 돌아오기를 기다린다. 나머지는 막 시작하는 중일 수 있어 잠깐 두고 본다.
                    delay(if (it == SdState.Failed(SdFailureReason.DISCONNECTED)) RETURN else SETTLE)
                    stopSelf()
                }
            }
        }

    /** 큰 녹음은 몇 시간이 걸린다. 서비스가 끝날 때 놓는다. */
    @SuppressLint("WakelockTimeout")
    private fun hold() {
        if (wakeLock != null) return
        wakeLock = getSystemService(PowerManager::class.java)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "LibreOmi:sync")
            .apply { acquire() }
    }

    override fun onDestroy() {
        scope.cancel()
        wakeLock?.release()
        wakeLock = null
    }

    companion object {
        private val RETURN = 5.minutes
        private val SETTLE = 12.seconds

        @Volatile private var started: CompletableDeferred<Boolean>? = null

        /** 포그라운드가 된 것을 확인하고 돌아온다. 시스템이 막으면 false이고, 그때는 옮기지 않는다. */
        suspend fun start(context: Context): Boolean {
            val result = CompletableDeferred<Boolean>().also { started = it }
            return try {
                context.startService(Intent(context, SyncService::class.java))
                withTimeoutOrNull(5_000) { result.await() } == true
            } catch (e: IllegalStateException) {
                Log.w(AndroidLog.TAG, "task=sdcard.service result=blocked error=${e.javaClass.simpleName}")
                false
            }
        }
    }
}
