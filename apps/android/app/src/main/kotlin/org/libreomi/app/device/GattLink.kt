package org.libreomi.app.device

import android.annotation.SuppressLint
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothGatt
import android.bluetooth.BluetoothGattCallback
import android.bluetooth.BluetoothGattCharacteristic
import android.bluetooth.BluetoothGattDescriptor
import android.bluetooth.BluetoothStatusCodes
import android.content.Context
import android.os.Build
import java.util.UUID
import kotlinx.coroutines.CompletableDeferred

/** 연결 하나. 끊기면 버리고 새로 만든다. 권한은 [BleController]가 먼저 확인한다. */
@SuppressLint("MissingPermission")
@Suppress("DEPRECATION") // API 32 이하의 콜백과 쓰기 함수.
class GattLink(
    private val context: Context,
    private val device: BluetoothDevice,
    /** 알림을 받은 순서대로 부른다. 바로 돌아와야 한다. */
    private val onData: (UUID, ByteArray) -> Unit,
) {
    private val queue = GattQueue(onStuck = ::close)
    private val opened = CompletableDeferred<Int>()
    private val closed = CompletableDeferred<Unit>()
    private var gatt: BluetoothGatt? = null
    private var characteristics = emptyMap<UUID, BluetoothGattCharacteristic>()

    val isClosed get() = closed.isCompleted

    private val callback = object : BluetoothGattCallback() {
        override fun onConnectionStateChange(g: BluetoothGatt, status: Int, newState: Int) {
            if (status == BluetoothGatt.GATT_SUCCESS && newState == BluetoothGatt.STATE_CONNECTED) {
                opened.complete(status)
            } else if (newState == BluetoothGatt.STATE_DISCONNECTED) {
                opened.complete(if (status == BluetoothGatt.GATT_SUCCESS) BluetoothGatt.GATT_FAILURE else status)
                close()
            }
        }

        override fun onMtuChanged(g: BluetoothGatt, mtu: Int, status: Int) = done(MTU, status, mtu)

        override fun onServicesDiscovered(g: BluetoothGatt, status: Int) = done(SERVICES, status, Unit)

        @Deprecated("API 32 이하")
        override fun onCharacteristicRead(g: BluetoothGatt, c: BluetoothGattCharacteristic, status: Int) =
            onCharacteristicRead(g, c, c.value ?: ByteArray(0), status)

        override fun onCharacteristicRead(g: BluetoothGatt, c: BluetoothGattCharacteristic, value: ByteArray, status: Int) =
            done("read" to c.uuid, status, value)

        override fun onCharacteristicWrite(g: BluetoothGatt, c: BluetoothGattCharacteristic, status: Int) =
            done("write" to c.uuid, status, Unit)

        override fun onDescriptorWrite(g: BluetoothGatt, d: BluetoothGattDescriptor, status: Int) =
            done("subscribe" to d.characteristic.uuid, status, Unit)

        @Deprecated("API 32 이하")
        override fun onCharacteristicChanged(g: BluetoothGatt, c: BluetoothGattCharacteristic) =
            onCharacteristicChanged(g, c, c.value ?: ByteArray(0))

        override fun onCharacteristicChanged(g: BluetoothGatt, c: BluetoothGattCharacteristic, value: ByteArray) =
            onData(c.uuid, value)

        private fun done(key: Any, status: Int, value: Any) =
            queue.complete(key, value.takeIf { status == BluetoothGatt.GATT_SUCCESS })
    }

    /** 연결되면 `GATT_SUCCESS`, 아니면 GATT 상태. [auto]면 기기가 나타날 때까지 기다린다. */
    suspend fun open(auto: Boolean): Int {
        val created = device.connectGatt(context, auto, callback, BluetoothDevice.TRANSPORT_LE)
            ?: return BluetoothGatt.GATT_FAILURE
        synchronized(this) {
            gatt = created
            // 이 줄에 오기 전에 끊겼으면 close가 닫지 못했다.
            if (isClosed) created.close()
        }
        return opened.await()
    }

    suspend fun requestMtu(size: Int): Int? = run(MTU) { it.requestMtu(size) }

    suspend fun discover(): Boolean {
        val g = synchronized(this) { gatt } ?: return false
        run<Unit>(SERVICES) { it.discoverServices() } ?: return false
        characteristics = g.services.flatMap { it.characteristics }.associateBy { it.uuid }
        return true
    }

    operator fun contains(id: UUID) = id in characteristics

    suspend fun read(id: UUID): ByteArray? {
        val c = characteristics[id] ?: return null
        return run("read" to id) { it.readCharacteristic(c) }
    }

    suspend fun write(id: UUID, bytes: ByteArray): Boolean {
        val c = characteristics[id] ?: return false
        val type = if (c.properties and BluetoothGattCharacteristic.PROPERTY_WRITE != 0) {
            BluetoothGattCharacteristic.WRITE_TYPE_DEFAULT
        } else {
            BluetoothGattCharacteristic.WRITE_TYPE_NO_RESPONSE
        }
        return run<Unit>("write" to id) {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                it.writeCharacteristic(c, bytes, type) == BluetoothStatusCodes.SUCCESS
            } else {
                c.writeType = type
                c.value = bytes
                it.writeCharacteristic(c)
            }
        } != null
    }

    suspend fun subscribe(id: UUID, on: Boolean = true): Boolean {
        val c = characteristics[id] ?: return false
        val descriptor = c.getDescriptor(CLIENT_CONFIG) ?: return false
        val value = when {
            !on -> BluetoothGattDescriptor.DISABLE_NOTIFICATION_VALUE
            c.properties and BluetoothGattCharacteristic.PROPERTY_NOTIFY != 0 ->
                BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE
            else -> BluetoothGattDescriptor.ENABLE_INDICATION_VALUE
        }
        return run<Unit>("subscribe" to id) {
            if (!it.setCharacteristicNotification(c, on)) {
                false
            } else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                it.writeDescriptor(descriptor, value) == BluetoothStatusCodes.SUCCESS
            } else {
                descriptor.value = value
                it.writeDescriptor(descriptor)
            }
        } != null
    }

    /** 결과 콜백이 공개 API에 없다. 실패해도 느릴 뿐이라 확인하지 않는다. */
    fun setFast(fast: Boolean) {
        val priority = if (fast) BluetoothGatt.CONNECTION_PRIORITY_HIGH else BluetoothGatt.CONNECTION_PRIORITY_BALANCED
        synchronized(this) { gatt }?.requestConnectionPriority(priority)
    }

    suspend fun awaitClosed() = closed.await()

    fun close() {
        if (!closed.complete(Unit)) return
        opened.complete(BluetoothGatt.GATT_FAILURE)
        queue.close()
        synchronized(this) {
            gatt?.disconnect()
            gatt?.close()
        }
    }

    private suspend fun <T : Any> run(key: Any, start: (BluetoothGatt) -> Boolean): T? {
        val g = synchronized(this) { gatt } ?: return null
        return queue.run(key) { start(g) }
    }

    private companion object {
        const val MTU = "mtu"
        const val SERVICES = "services"

        /** Bluetooth 표준의 Client Characteristic Configuration. */
        val CLIENT_CONFIG: UUID = UUID.fromString("00002902-0000-1000-8000-00805f9b34fb")
    }
}
