package org.libreomi.app.session

import android.annotation.SuppressLint
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import android.util.Log
import androidx.core.app.ServiceCompat
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.withTimeoutOrNull
import org.libreomi.app.App
import org.libreomi.app.device.canConnect
import org.libreomi.app.platform.AndroidLog
import org.libreomi.app.platform.Notifications
import uniffi.weft.Source

/** 녹음하는 동안 프로세스와 CPU를 붙들어 둔다. 하는 일은 없고 [Recorder]가 켜고 끈다. */
class RecordingService : Service() {
    private var wakeLock: PowerManager.WakeLock? = null

    override fun onBind(intent: Intent?): IBinder? = null

    /** 이미 떠 있어도 다시 불러 유형과 알림을 바꾼다. */
    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent == null) {
            // 녹음하던 프로세스가 죽어 시스템이 다시 띄웠다. 앱이 깨어나 위젯과 알림을 바로잡는 것으로 됐다.
            stopSelf()
            return START_NOT_STICKY
        }
        val source = if (intent.getBooleanExtra(PHONE_MIC, false)) Source.PHONE_MIC else Source.OMI
        val notifications = (application as App).graph.notifications
        val ok = try {
            ServiceCompat.startForeground(
                this,
                Notifications.SESSION_ID,
                notifications.session(source, waitingForDevice = false, since = System.currentTimeMillis()),
                type(source),
            )
            true
        } catch (e: RuntimeException) {
            // 앱이 뒤에 있거나(ForegroundServiceStartNotAllowedException) 권한이 없다(SecurityException).
            Log.w(AndroidLog.TAG, "task=service.start result=blocked error=${e.javaClass.simpleName}")
            false
        }
        if (ok) hold() else stopSelf()
        started?.complete(ok)
        return if (ok) START_STICKY else START_NOT_STICKY
    }

    /** 녹음은 몇 시간이고 이어진다. 서비스가 끝날 때 놓는다. */
    @SuppressLint("WakelockTimeout")
    private fun hold() {
        if (wakeLock != null) return
        wakeLock = getSystemService(PowerManager::class.java)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "LibreOmi:recording")
            .apply { acquire() }
    }

    /** 최근 앱에서 지웠다. 남은 조각까지 저장한 뒤 [Recorder]가 서비스를 내린다. */
    override fun onTaskRemoved(rootIntent: Intent?) {
        (application as App).graph.session.leave()
    }

    override fun onDestroy() {
        wakeLock?.release()
        wakeLock = null
    }

    companion object {
        private const val PHONE_MIC = "phone_mic"

        @Volatile private var started: CompletableDeferred<Boolean>? = null

        /** 포그라운드가 된 것을 확인하고 돌아온다. 시스템이 막으면 false. */
        suspend fun start(context: Context, source: Source): Boolean {
            val result = CompletableDeferred<Boolean>().also { started = it }
            val intent = Intent(context, RecordingService::class.java).putExtra(PHONE_MIC, source == Source.PHONE_MIC)
            return try {
                try {
                    context.startService(intent)
                } catch (e: IllegalStateException) {
                    // 앱이 죽어 있을 때 위젯이나 알림을 누르면 이쪽만 허용된다. startForeground가 거절되면 앱을
                    // 죽이므로 권한이 있을 때만 쓴다. 폰 마이크는 뒤에서 시작할 수 없다.
                    if (source != Source.OMI || !context.canConnect()) throw e
                    context.startForegroundService(intent)
                }
                withTimeoutOrNull(5_000) { result.await() } == true
            } catch (e: IllegalStateException) {
                Log.w(AndroidLog.TAG, "task=service.start result=blocked error=${e.javaClass.simpleName}")
                false
            } catch (e: SecurityException) {
                Log.w(AndroidLog.TAG, "task=service.start result=blocked error=${e.javaClass.simpleName}")
                false
            }
        }

        fun stop(context: Context) {
            context.stopService(Intent(context, RecordingService::class.java))
        }

        /** 유형마다 요구하는 권한이 다르다. 쓰는 것만 말해야 폰 마이크만 허용한 사람도 녹음한다. */
        private fun type(source: Source) = when {
            source != Source.PHONE_MIC -> ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE
            Build.VERSION.SDK_INT >= Build.VERSION_CODES.R -> ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE
            else -> 0
        }
    }
}
