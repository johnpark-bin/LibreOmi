package org.libreomi.app.session

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import org.libreomi.app.App
import org.libreomi.app.widget.canToggleWidgetSource
import org.libreomi.app.widget.nextWidgetInputSource
import org.libreomi.app.widget.parseWidgetInputSource
import org.libreomi.app.widget.widgetInputSourceValue
import org.libreomi.app.widget.widgetState
import uniffi.weft.Source

/** 백그라운드에서 휴대폰 마이크 시작 브로드캐스트가 OS에 막혔을 때 앱 열기 안내 알림을 띄워야 하는지. */
internal fun shouldNotifyPhoneMicBlocked(
    source: Source,
    problem: SessionProblem?,
    inForeground: Boolean,
): Boolean = source == Source.PHONE_MIC && problem == SessionProblem.ServiceBlocked && !inForeground

/**
 * 알림과 위젯에서 녹음을 켜고 끄거나 입력 소스를 바꾼다. 사용자가 누른 것이라 앱이 뒤에 있어도 서비스를 시작할 수 있다.
 * 처리가 끝날 때까지 방송을 붙들어, 그 전에 프로세스가 얼지 않게 한다.
 */
class RecordingSwitch : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val graph = (context.applicationContext as App).graph
        val pending = goAsync()
        graph.scope.launch {
            try {
                withTimeoutOrNull(8_000) {
                    when (intent.action) {
                        SOURCE_TOGGLE -> {
                            val settings = graph.data.settings.value
                            val snapshot = graph.session.snapshot.value
                            val overview = graph.device.overview.value
                            val state = widgetState(
                                session = snapshot?.state,
                                source = snapshot?.source,
                                problem = graph.session.problem.value,
                                paused = graph.session.paused.value,
                                overview = overview,
                                held = 0,
                                hasDevice = settings.savedDeviceId.isNotEmpty(),
                                allowed = true,
                                inputSource = parseWidgetInputSource(settings.widgetInputSource),
                                micAllowed = true,
                            )
                            if (canToggleWidgetSource(state.phase)) {
                                graph.data.updateSettings {
                                    val next = nextWidgetInputSource(parseWidgetInputSource(widgetInputSource))
                                    copy(widgetInputSource = widgetInputSourceValue(next))
                                }
                            }
                            graph.widgets.refresh()
                        }
                        ON -> {
                            val rawSource = intent.getStringExtra(EXTRA_SOURCE)
                                ?: graph.data.settings.value.widgetInputSource
                            val source = parseWidgetInputSource(rawSource)
                            graph.session.switch(on = true, source = source)
                            if (shouldNotifyPhoneMicBlocked(source, graph.session.problem.value, graph.foreground.value)) {
                                graph.notifications.tapToRecord(Source.PHONE_MIC)
                            }
                            graph.widgets.refresh()
                        }
                        OFF -> {
                            graph.session.switch(on = false, source = null)
                            graph.widgets.refresh()
                        }
                    }
                }
            } finally {
                pending.finish()
            }
        }
    }

    companion object {
        private const val ON = "org.libreomi.app.RECORDING_ON"
        private const val OFF = "org.libreomi.app.RECORDING_OFF"
        private const val SOURCE_TOGGLE = "org.libreomi.app.WIDGET_SOURCE_TOGGLE"
        private const val EXTRA_SOURCE = "source"

        private const val REQ_OFF = 0
        private const val REQ_ON_OMI = 1
        private const val REQ_ON_PHONE = 2
        private const val REQ_SOURCE_TOGGLE = 3

        fun intent(context: Context, on: Boolean, source: Source? = null): PendingIntent {
            val action = if (on) ON else OFF
            val requestCode = when {
                !on -> REQ_OFF
                source == Source.PHONE_MIC -> REQ_ON_PHONE
                else -> REQ_ON_OMI
            }
            val broadcast = Intent(action, null, context, RecordingSwitch::class.java)
                .addFlags(Intent.FLAG_RECEIVER_FOREGROUND)
            if (on && source != null) {
                broadcast.putExtra(EXTRA_SOURCE, widgetInputSourceValue(source))
            }
            return PendingIntent.getBroadcast(
                context,
                requestCode,
                broadcast,
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
        }

        fun sourceToggleIntent(context: Context): PendingIntent = PendingIntent.getBroadcast(
            context,
            REQ_SOURCE_TOGGLE,
            Intent(SOURCE_TOGGLE, null, context, RecordingSwitch::class.java)
                .addFlags(Intent.FLAG_RECEIVER_FOREGROUND),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
    }
}
