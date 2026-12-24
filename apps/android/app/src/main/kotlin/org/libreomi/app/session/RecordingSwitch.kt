package org.libreomi.app.session

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import org.libreomi.app.App

/**
 * 알림과 위젯에서 녹음을 켜고 끈다. 사용자가 누른 것이라 앱이 뒤에 있어도 서비스를 시작할 수 있다.
 * 처리가 끝날 때까지 방송을 붙들어, 그 전에 프로세스가 얼지 않게 한다.
 */
class RecordingSwitch : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val graph = (context.applicationContext as App).graph
        val pending = goAsync()
        graph.scope.launch {
            try {
                withTimeoutOrNull(8_000) { graph.session.switch(intent.action == ON) }
            } finally {
                pending.finish()
            }
        }
    }

    companion object {
        private const val ON = "org.libreomi.app.RECORDING_ON"
        private const val OFF = "org.libreomi.app.RECORDING_OFF"

        fun intent(context: Context, on: Boolean): PendingIntent = PendingIntent.getBroadcast(
            context,
            0,
            Intent(if (on) ON else OFF, null, context, RecordingSwitch::class.java).addFlags(Intent.FLAG_RECEIVER_FOREGROUND),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
    }
}
