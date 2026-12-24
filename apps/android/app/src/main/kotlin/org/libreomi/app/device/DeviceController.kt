package org.libreomi.app.device

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/** 화면과 세션이 보는 웨어러블. BLE 세부는 이 뒤에 숨긴다. */
interface DeviceController {
    val state: StateFlow<DeviceState>
    val scan: StateFlow<ScanState>
    val sd: StateFlow<SdState>

    /** 끊긴 뒤에도 마지막 값이 남는다. */
    val overview: StateFlow<DeviceOverview>

    /** 10초 동안 찾는다. 필요한 권한은 화면이 먼저 받는다. */
    fun startScan()
    fun stopScan()

    /** 사용자가 고른 기기에 연결하고 저장한다. 끊겨도 사용자가 끊을 때까지 다시 잇는다. */
    fun connect(id: String, name: String)

    /** 끊고 자동 재연결도 멈춘다. 저장한 기기는 남는다. */
    fun disconnect()

    /** 끊고 저장한 기기를 잊는다. */
    fun forget()

    /** 0–100. */
    suspend fun setLedBrightness(percent: Int): Boolean

    /** 0–8. */
    suspend fun setMicGain(level: Int): Boolean

    /** SD 카드에 남은 녹음을 다시 확인한다. */
    fun checkSd()
    fun startSd()
    fun cancelSd()

    /** 옮기지 않고 기기의 녹음을 지운다. 되돌릴 수 없으므로 화면이 먼저 묻는다. */
    fun clearSd()
}

data class DeviceState(
    val link: DeviceLink = DeviceLink.DISCONNECTED,
    val id: String = "",
    val name: String = "",
    /** 연결된 동안에만 있다. */
    val info: DeviceInfo? = null,
    val battery: Int? = null,
    val error: DeviceError? = null,
)

enum class DeviceLink {
    DISCONNECTED,
    CONNECTING,
    CONNECTED,

    /** 끊긴 기기를 기다리고 있다. */
    RECONNECTING,
}

enum class DeviceError { BLUETOOTH_OFF, PERMISSION, MTU_TOO_SMALL, NOT_AN_OMI, UNSUPPORTED_CODEC, TIMEOUT, FAILED }

data class DeviceInfo(
    val model: String,
    val firmware: String,
    val hardware: String,
    val manufacturer: String,
    val mtu: Int,
    /** 코덱 특성의 원래 값. 읽지 못했으면 null. */
    val codec: Int?,
    val hasButton: Boolean,
    val hasStorage: Boolean,
    /** 지원하지 않으면 null. */
    val ledBrightness: Int?,
    val micGain: Int?,
)

data class FoundDevice(val id: String, val name: String, val rssi: Int)

data class ScanState(val running: Boolean = false, val found: List<FoundDevice> = emptyList(), val error: DeviceError? = null)

sealed interface SdState {
    /** 연결되지 않았거나 SD 카드가 없는 기기. */
    data object Unavailable : SdState
    data object Checking : SdState
    data object Empty : SdState
    data class Pending(val seconds: Int, val bytes: Long) : SdState

    /** [secondsLeft]는 속도를 알 만큼 받기 전에는 null이다. */
    data class Syncing(val progress: Float, val secondsLeft: Int? = null) : SdState

    /** 옮겼다. 전사는 대기열이 한다. */
    data object Done : SdState
    data class Failed(val reason: SdFailureReason) : SdState
}

enum class SdFailureReason { DISCONNECTED, STALLED, INCOMPLETE, DEVICE, DISK, UNSUPPORTED_CODEC }

/** BLE 구현이 들어오기 전의 자리. */
object NoDevice : DeviceController {
    override val state = MutableStateFlow(DeviceState())
    override val scan = MutableStateFlow(ScanState())
    override val sd = MutableStateFlow<SdState>(SdState.Unavailable)
    override val overview = MutableStateFlow(DeviceOverview())
    override fun startScan() = Unit
    override fun stopScan() = Unit
    override fun connect(id: String, name: String) = Unit
    override fun disconnect() = Unit
    override fun forget() = Unit
    override suspend fun setLedBrightness(percent: Int) = false
    override suspend fun setMicGain(level: Int) = false
    override fun checkSd() = Unit
    override fun startSd() = Unit
    override fun cancelSd() = Unit
    override fun clearSd() = Unit
}
