package org.libreomi.app.platform

import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.util.Log
import androidx.core.app.ServiceCompat
import org.libreomi.app.App

/**
 * MCP를 켜 둔 동안 프로세스를 붙들어 둔다. 녹음하지 않아도 답하게 하는 것이 전부이고, 여닫는 일은 [McpServer]가 한다.
 */
// ponytail: 웨이크락은 잡지 않는다. 하루 종일 떠 있어 배터리를 쓴다. 화면을 끈 폰이 답을 놓치면 요청하는 동안만 잡는다.
class McpService : Service() {
    override fun onBind(intent: Intent?): IBinder? = null

    /** 이미 떠 있어도 다시 불러 알림의 언어를 바꾼다. 시스템이 다시 띄웠을 때(intent가 null)도 같다. */
    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val type = if (Build.VERSION.SDK_INT >= 34) ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE else 0
        return try {
            ServiceCompat.startForeground(this, Notifications.MCP_ID, (application as App).graph.notifications.mcp(), type)
            START_STICKY
        } catch (e: RuntimeException) {
            // 앱이 뒤에 있는데 배터리 최적화에서 빠져 있지 않다. 앱을 열면 다시 띄운다.
            Log.w(AndroidLog.TAG, "task=mcp.service result=blocked error=${e.javaClass.simpleName}")
            stopSelf()
            START_NOT_STICKY
        }
    }

    companion object {
        fun set(context: Context, on: Boolean) {
            val intent = Intent(context, McpService::class.java)
            if (!on) {
                context.stopService(intent)
                return
            }
            try {
                try {
                    // startForegroundService는 알림을 내기 전에 멈추면 앱을 죽인다. 바로 껐다 켤 수 있는 화면에서는 이쪽이다.
                    context.startService(intent)
                } catch (e: IllegalStateException) {
                    // 재부팅이나 앱 갱신으로 깨어났을 때는 이쪽만 허용된다.
                    context.startForegroundService(intent)
                }
            } catch (e: IllegalStateException) {
                Log.w(AndroidLog.TAG, "task=mcp.service result=blocked error=${e.javaClass.simpleName}")
            }
        }
    }
}
