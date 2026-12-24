package org.libreomi.app.debug

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.util.Log
import androidx.core.content.edit
import kotlinx.coroutines.launch
import org.libreomi.app.App
import org.libreomi.app.platform.AndroidLog
import org.libreomi.app.platform.isBatteryUnrestricted
import uniffi.libreomi.Backend
import uniffi.libreomi.SecretKey
import uniffi.libreomi.Source

/**
 * 화면 없이 플랫폼 계층을 움직인다. 쓰는 법은 docs/09-device-verification.md §11에 있다.
 * `adb shell am broadcast -n org.libreomi.app.next/org.libreomi.app.debug.DebugReceiver --es do <이름> --ei n <수>`
 */
class DebugReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val graph = (context.applicationContext as App).graph
        val number = intent.getIntExtra("n", 0)
        val pending = goAsync()
        graph.scope.launch {
            try {
                when (intent.getStringExtra("do")) {
                    // 닿지 않는 서버를 고르면 모델과 키 없이도 녹음이 이어지고 오디오가 파일로 쌓인다.
                    "offline" -> {
                        graph.data.io { setSecret(SecretKey.SERVER_TOKEN, "debug") }
                        graph.data.updateSettings { copy(stt = Backend.SERVER, serverUrl = "http://127.0.0.1:9") }
                    }
                    "mic" -> graph.session.start(Source.PHONE_MIC)
                    "omi" -> graph.session.start(Source.OMI)
                    "stop" -> graph.session.stop()
                    "on" -> graph.session.switch(true)
                    "test" -> Log.i(TAG, "test bytes=${graph.session.recordTest(Source.PHONE_MIC, number)?.size}")
                    "exact" -> graph.data.updateSettings { copy(exactTaskReminders = true) }
                    "task" -> graph.data.io {
                        saveTask(null, "debug $number", null, System.currentTimeMillis() + number * 1_000L)
                    }
                    // 실제로 쓰는 기기의 등록은 덮지 않는다.
                    "pair" -> graph.data.updateSettings {
                        if (savedDeviceId.isEmpty()) copy(savedDeviceId = "00:00:00:00:00:00", savedDeviceName = "debug") else this
                    }
                    "heard" -> graph.silence.sync(heard = true)
                    // 마지막 소리를 n분 앞당긴다.
                    "silent" -> {
                        val prefs = context.getSharedPreferences("silence", Context.MODE_PRIVATE)
                        prefs.edit {
                            for (key in listOf("wall", "uptime")) putLong(key, prefs.getLong(key, 0) - number * 60_000L)
                        }
                        graph.silence.sync()
                    }
                    "state" -> Log.i(
                        TAG,
                        "session=${graph.session.snapshot.value?.state} paused=${graph.session.paused.value} problem=${graph.session.problem.value} " +
                            "device=${graph.device.state.value.copy(id = "")} sd=${graph.device.sd.value} " +
                            "found=${graph.device.scan.value.found.map { it.name }} scan=${graph.device.scan.value.error} " +
                            "battery_unrestricted=${isBatteryUnrestricted(context)}",
                    )
                    "scan" -> graph.device.startScan()
                    "connect" -> graph.device.scan.value.found.firstOrNull()?.let { graph.device.connect(it.id, it.name) }
                    // 에뮬레이터에는 붙을 기기가 없다. 저장한 기기가 있을 때의 위젯과 알림을 볼 때 쓴다.
                    "save-device" -> graph.data.updateSettings { copy(savedDeviceId = "00:11:22:33:44:55", savedDeviceName = "Omi") }
                    "disconnect" -> graph.device.disconnect()
                    "forget" -> graph.device.forget()
                    "gain" -> Log.i(TAG, "gain ok=${graph.device.setMicGain(number)}")
                    "led" -> Log.i(TAG, "led ok=${graph.device.setLedBrightness(number)}")
                    "sd" -> graph.device.startSd()
                    "sd-cancel" -> graph.device.cancelSd()
                }
            } finally {
                pending.finish()
            }
        }
    }

    private companion object {
        const val TAG = "${AndroidLog.TAG}Debug"
    }
}
