package org.libreomi.app.platform

import android.util.Log
import uniffi.libreomi.LogLevel
import uniffi.libreomi.LogSink

/** 코어의 로그를 logcat으로 넘긴다: `adb logcat -s LibreOmi`. */
object AndroidLog : LogSink {
    override fun log(level: LogLevel, message: String) {
        when (level) {
            LogLevel.ERROR -> Log.e(TAG, message)
            LogLevel.WARN -> Log.w(TAG, message)
            LogLevel.INFO -> Log.i(TAG, message)
            LogLevel.DEBUG -> Log.d(TAG, message)
        }
    }

    const val TAG = "LibreOmi"
}
