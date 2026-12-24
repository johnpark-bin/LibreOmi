package org.libreomi.app.platform

import android.content.Context
import android.os.PowerManager

/** 배터리 최적화에서 빠져 있는지. 빠져 있어야 앱이 뒤에 있을 때 다시 연결돼도 녹음을 시작할 수 있다. */
fun isBatteryUnrestricted(context: Context): Boolean =
    context.getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(context.packageName)
