package org.libreomi.app.device

import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.flow
import uniffi.libreomi.DeviceStatus
import uniffi.libreomi.DeviceStorage

/** 화면, 알림, 위젯이 함께 보는 기기의 상태. 끊긴 동안에는 마지막으로 읽은 값이다. */
data class DeviceOverview(
    val link: DeviceLink = DeviceLink.DISCONNECTED,
    val battery: Int? = null,
    val storage: DeviceStorage? = null,
    val transfer: SdState = SdState.Unavailable,
    /** 기기와 마지막으로 이어져 있던 때. 이어진 적이 없으면 null. */
    val checkedAt: Long? = null,
)

/**
 * 연결된 동안 읽은 값을 남기고, 끊기면 남긴 값을 내놓는다.
 * [load]는 그 기기의 마지막 값이고, 저장한 기기가 아니면 null이다.
 */
fun overviews(
    states: Flow<DeviceState>,
    storages: Flow<DeviceStorage?>,
    transfers: Flow<SdState>,
    load: suspend (id: String) -> DeviceStatus?,
    save: suspend (DeviceStatus) -> Unit,
    now: () -> Long = System::currentTimeMillis,
): Flow<DeviceOverview> = flow {
    var last: DeviceStatus? = null
    var shown: DeviceState? = null
    combine(states, storages, transfers, ::Triple).collect { (device, storage, transfer) ->
        val connected = device.link == DeviceLink.CONNECTED
        val wasConnected = shown?.link == DeviceLink.CONNECTED && shown?.id == device.id
        // 새 기기는 연결된 뒤에야 저장한 기기가 된다. 그때 옛 기기의 값을 버린다.
        if (shown?.id != device.id || connected && !wasConnected) last = load(device.id)
        shown = device
        val before = last
        if (connected || wasConnected) {
            val next = DeviceStatus(
                checkedAt = now(),
                battery = device.battery?.toUByte() ?: before?.battery,
                storage = if (device.info?.hasStorage == false) null else storage ?: before?.storage,
            )
            // 이어져 있는 동안에는 바뀐 값만, 끊기면 그때의 시각을 남긴다.
            if (!connected || before == null || next.copy(checkedAt = before.checkedAt) != before) {
                last = next
                save(next)
            }
        }
        emit(DeviceOverview(device.link, last?.battery?.toInt(), last?.storage, transfer, last?.checkedAt))
    }
}
