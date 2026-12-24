package org.libreomi.app.device

import android.Manifest
import android.annotation.SuppressLint
import android.bluetooth.BluetoothAdapter
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothGatt
import android.bluetooth.BluetoothManager
import android.bluetooth.le.ScanCallback
import android.bluetooth.le.ScanFilter
import android.bluetooth.le.ScanResult
import android.bluetooth.le.ScanSettings
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.os.Build
import android.os.ParcelUuid
import android.os.SystemClock
import android.util.Log
import java.util.UUID
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.cancelChildren
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.buffer
import kotlinx.coroutines.flow.callbackFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.firstOrNull
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.selects.select
import kotlinx.coroutines.withTimeoutOrNull
import org.libreomi.app.AppData
import org.libreomi.app.platform.AndroidLog
import org.libreomi.app.session.SyncService
import org.libreomi.app.session.Wearable
import uniffi.libreomi.Core
import uniffi.libreomi.CoreException
import uniffi.libreomi.DeviceStatus
import uniffi.libreomi.Haptic
import uniffi.libreomi.decodeDeviceInfo
import uniffi.libreomi.gatt

/**
 * 웨어러블 하나를 붙들고 있는다. 어느 기기를 원하는지([target])만 바깥에서 바꾸고, 연결과 재연결은
 * 코루틴 하나가 차례로 한다. 권한은 쓰기 직전에 확인한다.
 */
@SuppressLint("MissingPermission")
class BleController(
    private val context: Context,
    private val core: Core,
    private val data: AppData,
    private val scope: CoroutineScope,
    private val onAudio: () -> Unit,
) : DeviceController, Wearable {
    private class Target(val id: String, val name: String, val byUser: Boolean)

    /** 끝난 시도. [error]가 null이면 연결됐다가 끊긴 것이고 [heldMs]만큼 이어졌다. */
    private class Outcome(val error: DeviceError?, val heldMs: Long = 0)

    private class ScanFailed(code: Int) : Exception("scan failed: $code")

    private val adapter: BluetoothAdapter? = context.getSystemService(BluetoothManager::class.java)?.adapter
    private val bluetoothOn = MutableStateFlow(adapter?.isEnabled == true)

    private val target = MutableStateFlow<Target?>(null)
    @Volatile private var link: GattLink? = null

    private val current = MutableStateFlow(idle())
    override val state: StateFlow<DeviceState> = current.asStateFlow()
    private val scanning = MutableStateFlow(ScanState())
    override val scan: StateFlow<ScanState> = scanning.asStateFlow()
    private var scanJob: Job? = null

    private val sync = SdSync(core, scope) { SyncService.start(context) }
    override val sd: StateFlow<SdState> = sync.state
    override val overview: StateFlow<DeviceOverview> = overviews(state, sync.storage, sync.state, ::lastStatus, ::keepStatus)
        .stateIn(scope, SharingStarted.Eagerly, DeviceOverview())
    private val capture = BleCapture(context.filesDir.resolve("ble-captures"), scope)

    /** 켜는 쪽이 둘(녹음, SD 전송)이라 하나가 끝나도 다른 쪽이 쓰면 빠른 간격을 유지한다. */
    @Volatile private var streaming = false
    @Volatile private var syncing = false
    @Volatile private var logNextPacket = false

    init {
        context.registerReceiver(
            object : BroadcastReceiver() {
                override fun onReceive(context: Context, intent: Intent) {
                    bluetoothOn.value = adapter?.isEnabled == true
                }
            },
            IntentFilter(BluetoothAdapter.ACTION_STATE_CHANGED),
        )
        scope.launch { data.events.collect(sync::onEvent) }
        scope.launch { target.collectLatest { if (it == null) current.value = idle() else hold(it) } }
    }

    /** 저장한 기기를 기다린다. 이미 붙들고 있는 기기가 있으면 그대로 둔다. */
    override fun resume() {
        val saved = saved() ?: return
        target.compareAndSet(null, saved)
    }

    override fun connect(id: String, name: String) {
        val now = current.value
        if (now.link == DeviceLink.CONNECTED && now.id == id) return
        stopScan()
        target.value = Target(id, name, byUser = true)
    }

    override fun disconnect() {
        target.value = null
    }

    override fun forget() {
        target.value = null
        scope.launch {
            save("", "")
            if (target.value == null) current.value = idle()
        }
    }

    // --- 연결 ---

    private fun idle(error: DeviceError? = null) = data.settings.value.let {
        DeviceState(id = it.savedDeviceId, name = it.savedDeviceName, error = error)
    }

    private fun saved() = data.settings.value.takeIf { it.savedDeviceId.isNotEmpty() }
        ?.let { Target(it.savedDeviceId, it.savedDeviceName, byUser = false) }

    private suspend fun save(id: String, name: String) = try {
        data.updateSettings { copy(savedDeviceId = id, savedDeviceName = name) }
    } catch (e: CoreException) {
        Log.e(AndroidLog.TAG, "task=ble.save result=failed error=${e.javaClass.simpleName}")
    }

    private suspend fun lastStatus(id: String): DeviceStatus? = try {
        if (id == data.settings.value.savedDeviceId) data.io { deviceStatus() } else null
    } catch (e: CoreException) {
        Log.w(AndroidLog.TAG, "task=device.status result=failed error=${e.javaClass.simpleName}")
        null
    }

    private suspend fun keepStatus(status: DeviceStatus) = try {
        data.io { saveDeviceStatus(status) }
    } catch (e: CoreException) {
        Log.w(AndroidLog.TAG, "task=device.status result=failed error=${e.javaClass.simpleName}")
    }

    /** 취소될 때까지 연결하고, 끊기면 다시 기다린다. */
    private suspend fun hold(wanted: Target, lastError: DeviceError? = null) {
        val backoff = Backoff()
        var byUser = wanted.byUser
        var error = lastError
        while (true) {
            current.value = DeviceState(
                link = if (byUser) DeviceLink.CONNECTING else DeviceLink.RECONNECTING,
                id = wanted.id,
                name = wanted.name,
                error = error,
            )
            val outcome = whileBluetoothOn { attempt(wanted, byUser) }
            error = outcome.error
            Log.i(AndroidLog.TAG, "task=ble.link result=${error ?: "lost"} held_ms=${outcome.heldMs}")
            if (byUser && error != null) {
                val saved = saved()
                if (saved == null) {
                    current.value = idle(error)
                    return
                }
                // 새 기기에 붙지 못했다. 쓰던 기기를 다시 기다리되 이유는 남긴다.
                if (saved.id != wanted.id) return hold(saved, error)
            }
            byUser = false
            current.update { it.copy(link = DeviceLink.RECONNECTING, info = null, battery = null, error = error) }
            if (error == DeviceError.BLUETOOTH_OFF) bluetoothOn.first { it } else delay(backoff.next(outcome.heldMs))
        }
    }

    /** 블루투스를 끄면 GATT 콜백이 오지 않는 폰이 있다. 켜져 있는 동안만 기다린다. */
    private suspend fun whileBluetoothOn(block: suspend () -> Outcome): Outcome = coroutineScope {
        val work = async { block() }
        val off = async { bluetoothOn.first { !it } }
        select {
            work.onAwait { it }
            off.onAwait { Outcome(DeviceError.BLUETOOTH_OFF) }
        }.also { coroutineContext.cancelChildren() }
    }

    private suspend fun attempt(wanted: Target, byUser: Boolean): Outcome {
        if (!context.canConnect()) return Outcome(DeviceError.PERMISSION)
        val device = adapter?.takeIf { BluetoothAdapter.checkBluetoothAddress(wanted.id) }
            ?.getRemoteDevice(wanted.id) ?: return Outcome(DeviceError.FAILED)
        // 주소 유형을 모르는 기기(폰을 다시 켠 뒤)에는 autoConnect가 영영 붙지 않는다. 먼저 광고를 본다.
        val seen = !byUser && device.type == BluetoothDevice.DEVICE_TYPE_UNKNOWN
        if (seen) {
            val error = awaitAdvertisement(wanted)
            if (error != null) return Outcome(error)
        }
        val direct = byUser || seen
        var tries = 0
        while (true) {
            val link = GattLink(context, device, ::received)
            val status = try {
                val status = if (direct) withTimeoutOrNull(CONNECT_MS) { link.open(auto = false) } else link.open(auto = true)
                if (status == BluetoothGatt.GATT_SUCCESS) return serve(link, wanted, byUser)
                status
            } finally {
                link.close()
            }
            if (status == null) return Outcome(DeviceError.TIMEOUT)
            tries++
            delay(connectRetryDelay(status, tries).takeIf { direct } ?: return Outcome(DeviceError.FAILED))
        }
    }

    /** 연결된 링크를 쓸 수 있게 만들고 끊길 때까지 머문다. */
    private suspend fun serve(link: GattLink, wanted: Target, byUser: Boolean): Outcome {
        // MTU를 서비스 탐색보다 먼저 정한다. 뒤바뀌면 탐색이 멈추는 폰이 있다.
        val mtu = link.requestMtu(MTU) ?: return Outcome(DeviceError.TIMEOUT)
        if (mtu < GATT.minimumMtu.toInt()) return Outcome(DeviceError.MTU_TOO_SMALL)
        if (!link.discover()) return Outcome(DeviceError.FAILED)
        if (AUDIO !in link) return Outcome(DeviceError.NOT_AN_OMI)

        if (data.settings.value.captureBleSession) capture.start()
        try {
            val info = DeviceInfo(
                model = link.text(GATT.modelNumber),
                firmware = link.text(GATT.firmwareRevision),
                hardware = link.text(GATT.hardwareRevision),
                manufacturer = link.text(GATT.manufacturerName),
                mtu = mtu,
                codec = link.byte(CODEC),
                hasButton = BUTTON in link,
                hasStorage = STORAGE_LIST in link && STORAGE in link,
                ledBrightness = link.byte(LED),
                micGain = link.byte(MIC_GAIN),
            )
            capture.connected(mtu, info.codec)
            val battery = link.byte(BATTERY)
            if (info.hasButton && !link.subscribe(BUTTON)) return Outcome(DeviceError.FAILED)
            if (link.isClosed) return Outcome(DeviceError.FAILED)
            if (byUser) save(wanted.id, wanted.name)
            Log.i(AndroidLog.TAG, "task=ble.connect result=ok mtu=$mtu codec=${info.codec}")

            // 시계가 맞지 않으면 기기는 떨어져 있는 동안의 녹음을 저장하지 않는다.
            if (TIME_SYNC in link) link.write(TIME_SYNC, unixSeconds(System.currentTimeMillis()))

            val since = SystemClock.elapsedRealtime()
            this.link = link
            current.value = DeviceState(DeviceLink.CONNECTED, wanted.id, wanted.name, info, battery)
            link.subscribe(BATTERY)
            if (info.hasStorage) sync.attach(Storage(link, info.codec))
            link.awaitClosed()
            return Outcome(null, SystemClock.elapsedRealtime() - since)
        } finally {
            this.link = null
            streaming = false
            syncing = false
            capture.stop()
            sync.detach(returning = target.value?.id == wanted.id)
        }
    }

    private suspend fun GattLink.text(id: String) = read(UUID.fromString(id))?.let(::decodeDeviceInfo).orEmpty()

    private suspend fun GattLink.byte(id: UUID) = read(id)?.firstOrNull()?.toUByte()?.toInt()

    /** 바인더 스레드에서 도착 순서대로 온다. 코어의 전달 함수는 기다리지 않는다. */
    private fun received(id: UUID, bytes: ByteArray) {
        when (id) {
            AUDIO -> {
                if (logNextPacket) {
                    logNextPacket = false
                    Log.i(AndroidLog.TAG, "task=ble.audio result=first_packet bytes=${bytes.size}")
                }
                core.onAudioPacket(bytes)
                onAudio()
                capture.add("audio", bytes)
            }
            BUTTON -> {
                core.onButton(bytes)
                capture.add("button", bytes)
            }
            STORAGE -> {
                core.onSdPacket(bytes)
                capture.add("storage", bytes)
            }
            BATTERY -> {
                bytes.firstOrNull()?.let { level ->
                    current.update { if (it.link == DeviceLink.CONNECTED) it.copy(battery = level.toUByte().toInt()) else it }
                }
                capture.add("battery", bytes)
            }
        }
    }

    // --- 세션이 쓰는 것 ---

    /** 오디오 알림을 켜고 끈다. 연결이 없으면 false. 끊기면 저절로 꺼진다. */
    override suspend fun setStreaming(on: Boolean): Boolean {
        val link = link ?: return false
        streaming = on
        logNextPacket = on
        link.setFast(streaming || syncing)
        return link.subscribe(AUDIO, on)
    }

    /** 1, 2, 3 순서로 길게 울린다. */
    override suspend fun vibrate(level: Haptic) {
        link?.write(SPEAKER, byteArrayOf((level.ordinal + 1).toByte()))
    }

    // --- 기기 설정 ---

    override suspend fun setLedBrightness(percent: Int): Boolean {
        val value = percent.coerceIn(0, 100)
        return writeSetting(LED, value) { copy(ledBrightness = value) }
    }

    override suspend fun setMicGain(level: Int): Boolean {
        val value = level.coerceIn(0, 8)
        return writeSetting(MIC_GAIN, value) { copy(micGain = value) }
    }

    private suspend fun writeSetting(id: UUID, value: Int, change: DeviceInfo.() -> DeviceInfo): Boolean {
        if (link?.write(id, byteArrayOf(value.toByte())) != true) return false
        current.update { it.copy(info = it.info?.change()) }
        return true
    }

    // --- SD 카드 ---

    override fun checkSd() = sync.check()
    override fun startSd() = sync.start()
    override fun cancelSd() = sync.cancel()
    override fun clearSd() = sync.clear()

    private inner class Storage(private val link: GattLink, codec: Int?) : SdPort {
        override val codec = codec?.toUByte()
        override suspend fun list() = link.read(STORAGE_LIST)
        override suspend fun send(bytes: ByteArray) = link.write(STORAGE, bytes)
        override suspend fun listen(on: Boolean): Boolean {
            syncing = on
            link.setFast(streaming || syncing)
            return link.subscribe(STORAGE, on)
        }
    }

    // --- 스캔 ---

    override fun startScan() {
        scanJob?.cancel()
        scanJob = scope.launch {
            scanning.value = ScanState(running = true)
            val found = mutableMapOf<String, FoundDevice>()
            val error = when {
                !granted(SCAN_PERMISSION) -> DeviceError.PERMISSION
                !bluetoothOn.value -> DeviceError.BLUETOOTH_OFF
                else -> try {
                    // 서비스를 광고하지 않는 펌웨어도 찾으려고 필터는 받은 뒤에 건다.
                    withTimeoutOrNull(SCAN_MS) {
                        advertisements(emptyList(), ScanSettings.SCAN_MODE_LOW_LATENCY).collect { result ->
                            val name = result.scanRecord?.deviceName.orEmpty()
                            val advertisesOmi = result.scanRecord?.serviceUuids?.contains(OMI_SERVICE) == true
                            if (looksLikeOmi(name, advertisesOmi)) {
                                val id = result.device.address
                                // 광고와 스캔 응답이 나눠 오면 이름이 없는 결과가 뒤에 올 수 있다.
                                val shown = name.ifEmpty { found[id]?.name ?: "Omi" }
                                found[id] = FoundDevice(id, shown, result.rssi)
                                scanning.value = ScanState(true, found.values.sortedByDescending { it.rssi })
                            }
                        }
                    }
                    null
                } catch (_: ScanFailed) {
                    DeviceError.FAILED
                }
            }
            scanning.update { it.copy(running = false, error = error) }
        }
    }

    override fun stopScan() {
        scanJob?.cancel()
        scanning.update { it.copy(running = false) }
    }

    /** 화면이 꺼져 있어도 결과가 오도록 필터를 건다. */
    private suspend fun awaitAdvertisement(wanted: Target): DeviceError? {
        if (!granted(SCAN_PERMISSION)) return DeviceError.PERMISSION
        val filters = listOfNotNull(
            ScanFilter.Builder().setServiceUuid(OMI_SERVICE).build(),
            wanted.name.ifEmpty { null }?.let { ScanFilter.Builder().setDeviceName(it).build() },
        )
        while (true) {
            try {
                // 30분을 넘긴 스캔은 Android가 멈추다시피 하므로 그 전에 새로 건다.
                val seen = withTimeoutOrNull(RESCAN_MS) {
                    advertisements(filters, ScanSettings.SCAN_MODE_LOW_POWER).firstOrNull { it.device.address == wanted.id }
                }
                if (seen != null) return null
            } catch (_: ScanFailed) {
                return DeviceError.FAILED
            }
        }
    }

    private fun advertisements(filters: List<ScanFilter>, mode: Int): Flow<ScanResult> = callbackFlow {
        val scanner = adapter?.bluetoothLeScanner ?: throw ScanFailed(0)
        val callback = object : ScanCallback() {
            override fun onScanResult(callbackType: Int, result: ScanResult) {
                trySend(result)
            }

            override fun onScanFailed(errorCode: Int) {
                Log.w(AndroidLog.TAG, "task=ble.scan result=failed code=$errorCode")
                close(ScanFailed(errorCode))
            }
        }
        scanner.startScan(filters, ScanSettings.Builder().setScanMode(mode).build(), callback)
        awaitClose { if (adapter.isEnabled) scanner.stopScan(callback) }
    }.buffer(Channel.UNLIMITED)

    private fun granted(permission: String) =
        context.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED

    private companion object {
        val GATT = gatt()
        val OMI_SERVICE: ParcelUuid = ParcelUuid.fromString(GATT.omiService)
        val AUDIO: UUID = UUID.fromString(GATT.audioData)
        val CODEC: UUID = UUID.fromString(GATT.audioCodec)
        val BUTTON: UUID = UUID.fromString(GATT.buttonTrigger)
        val BATTERY: UUID = UUID.fromString(GATT.batteryLevel)
        val LED: UUID = UUID.fromString(GATT.ledDim)
        val MIC_GAIN: UUID = UUID.fromString(GATT.micGain)
        val SPEAKER: UUID = UUID.fromString(GATT.speakerData)
        val STORAGE: UUID = UUID.fromString(GATT.storageData)
        val STORAGE_LIST: UUID = UUID.fromString(GATT.storageControl)
        val TIME_SYNC: UUID = UUID.fromString(GATT.timeSync)

        const val MTU = 512
        const val CONNECT_MS = 10_000L
        const val SCAN_MS = 10_000L
        const val RESCAN_MS = 600_000L

        // API 30 이하의 스캔은 위치 권한을 본다.
        val SCAN_PERMISSION =
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) Manifest.permission.BLUETOOTH_SCAN else Manifest.permission.ACCESS_FINE_LOCATION
    }
}

/** Omi와 이어질 권한이 있는지. API 30 이하에서는 설치할 때 받는다. */
fun Context.canConnect(): Boolean = Build.VERSION.SDK_INT < Build.VERSION_CODES.S ||
    checkSelfPermission(Manifest.permission.BLUETOOTH_CONNECT) == PackageManager.PERMISSION_GRANTED
