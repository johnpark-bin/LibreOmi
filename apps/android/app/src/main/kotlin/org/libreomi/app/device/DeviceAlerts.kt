package org.libreomi.app.device

import kotlinx.coroutines.flow.StateFlow
import org.libreomi.app.AppData
import org.libreomi.app.platform.Notifications

/** 배터리와 뜻하지 않은 끊김을 알린다. */
class DeviceAlerts(
    private val data: AppData,
    private val notifications: Notifications,
    private val foreground: StateFlow<Boolean>,
) {
    private val battery = BatteryAlert()

    suspend fun follow(states: StateFlow<DeviceState>) {
        var last = DeviceLink.DISCONNECTED
        states.collect { state ->
            state.battery?.let { percent ->
                val level = battery.next(percent)
                if (level != null && data.settings.value.notifyBattery) notifications.battery(percent, level)
            }
            if (state.link == DeviceLink.CONNECTED) {
                notifications.clearDisconnected()
            } else if (last == DeviceLink.CONNECTED && state.link == DeviceLink.RECONNECTING && !foreground.value) {
                notifications.disconnected()
            }
            last = state.link
        }
    }
}
