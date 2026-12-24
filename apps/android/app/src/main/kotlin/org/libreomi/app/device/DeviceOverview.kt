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

/** 잠깐 떨어졌다 돌아올 때마다 뜨지 않도록, 이보다 짧게 밀린 녹음은 앞에 내세우지 않는다. */
private const val BACKLOG_SECONDS = 60u

/** 8시간. 깨어 있는 하루의 절반쯤이다. 그 전에 옮길 틈이 있다. */
private const val LOW_SPACE_SECONDS = 28_800u

/** 앞에 내세울 만큼 밀린 녹음의 초. 없으면 null. */
val DeviceOverview.backlogSeconds: Int?
    get() = storage?.pendingSeconds?.takeIf { it >= BACKLOG_SECONDS }?.toInt()

enum class StorageWarning { CLOCK, LOW_SPACE }

/** 기기가 떨어져 있는 동안의 녹음을 남기지 못하게 되는 문제. */
val DeviceOverview.storageWarning: StorageWarning?
    get() = when {
        // 연결할 때마다 시계를 맞추므로 끊긴 동안의 옛 값은 뜻이 없다.
        link == DeviceLink.CONNECTED && storage?.clockValid == false -> StorageWarning.CLOCK
        storage?.freeSeconds?.let { it < LOW_SPACE_SECONDS } == true -> StorageWarning.LOW_SPACE
        else -> null
    }
