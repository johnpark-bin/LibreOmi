package org.libreomi.app.device

import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.file.Files
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.concurrent.thread
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.libreomi.app.inference.NoInference
import uniffi.libreomi.Core
import uniffi.libreomi.DeviceStorage
import uniffi.libreomi.Event
import uniffi.libreomi.EventListener
import uniffi.libreomi.LogLevel
import uniffi.libreomi.LogSink
import uniffi.libreomi.SecretStore
import uniffi.libreomi.VaultFolder

/** 실제 코어와 흉내 낸 기기로 전송 하나를 끝까지 한다. */
class SdSyncTest {
    private val dir = Files.createTempDirectory("libreomi").toFile()
    private val scope = CoroutineScope(Dispatchers.Default)
    private val core = Core.open(
        dir.path,
        object : SecretStore {
            override fun get(key: String): String? = null
            override fun set(key: String, value: String) = Unit
        },
        object : VaultFolder {
            override fun read(path: String): ByteArray? = null
            override fun write(path: String, bytes: ByteArray) = Unit
            override fun delete(path: String) = Unit
        },
        NoInference,
        object : EventListener {
            override fun onEvent(event: Event) = this@SdSyncTest.sync.onEvent(event)
        },
        object : LogSink {
            override fun log(level: LogLevel, message: String) = println("$level $message")
        },
    )

    private val sync: SdSync = SdSync(core, scope) { held }

    @Volatile private var held = true

    /** 440바이트 묶음으로 [total]바이트를 내놓는다. [stopAt]까지 보내고 멈춘다. */
    private inner class Device(override val codec: UByte? = 20u, var total: Int = 88_000, var stopAt: Int = Int.MAX_VALUE) : SdPort {
        val commands = CopyOnWriteArrayList<List<Byte>>()
        var listening = false
        var status = 100

        override suspend fun list(): ByteArray =
            ByteBuffer.allocate(8).order(ByteOrder.LITTLE_ENDIAN).putInt(total).putInt(0).array()

        override suspend fun listen(on: Boolean): Boolean {
            listening = on
            return true
        }

        override suspend fun send(bytes: ByteArray): Boolean {
            commands += bytes.toList()
            when (bytes[0].toInt()) {
                0 -> {
                    val offset = ByteBuffer.wrap(bytes, 2, 4).int
                    thread {
                        val block = ByteArray(440).also { it[0] = 80 }
                        for (at in offset until minOf(total, stopAt) step 440) core.onSdPacket(block)
                        if (stopAt >= total) core.onSdPacket(byteArrayOf(status.toByte()))
                    }
                }
                1 -> total = 0
            }
            return true
        }
    }

    @After
    fun close() {
        core.shutdown()
        core.close()
        scope.cancel()
        dir.deleteRecursively()
    }

    private fun waitFor(match: (SdState) -> Boolean) = runBlocking { withTimeout(5_000) { sync.state.first(match) } }

    @Test
    fun `다 옮긴 뒤에만 기기에서 지운다`() {
        val device = Device()
        sync.attach(device)
        assertEquals(SdState.Pending(11, 88_000), waitFor { it is SdState.Pending })
        assertEquals(DeviceStorage(88_000uL, 11u, null, null, null), sync.storage.value)
        sync.start()
        waitFor { it == SdState.Done }
        assertEquals(0uL, sync.storage.value?.usedBytes)
        assertEquals(listOf<Byte>(0, 1), device.commands.map { it[0] })
        assertTrue(!device.listening)
        assertEquals("transcribe", core.jobs().single().kind)
        sync.check()
        waitFor { it == SdState.Empty }
    }

    /** 읽어 간 만큼 스스로 지우는 링 저장소. */
    private inner class RingDevice : SdPort {
        override val codec: UByte = 21u
        val commands = CopyOnWriteArrayList<Byte>()
        var records = 1_000

        override suspend fun list(): ByteArray =
            ByteBuffer.allocate(16).order(ByteOrder.LITTLE_ENDIAN).putInt(records * 444).putInt(records).putInt(0).putInt(1).array()

        override suspend fun listen(on: Boolean) = true

        override suspend fun send(bytes: ByteArray): Boolean {
            commands += bytes[0]
            when (bytes[0].toInt()) {
                0x10 -> core.onSdPacket(ByteBuffer.allocate(31).put(2).putLong(0).putLong(records.toLong()).array())
                0x11 -> {
                    core.onSdPacket(ByteBuffer.allocate(13).put(5).putLong(0).array())
                    repeat(records) { core.onSdPacket(ByteBuffer.allocate(445).put(3).putInt(1_790_000_000 + it / 16).put(120).array()) }
                    core.onSdPacket(ByteBuffer.allocate(10).put(4).put(0).putLong(records.toLong()).array())
                    records = 0
                }
            }
            return true
        }
    }

    @Test
    fun `링 저장소는 읽고 나서 따로 비우지 않는다`() {
        val device = RingDevice()
        sync.attach(device)
        assertEquals(SdState.Pending(100, 444_000), waitFor { it is SdState.Pending })
        sync.start()
        waitFor { it == SdState.Done }
        assertEquals(listOf<Byte>(0x10, 0x11, 0x12), device.commands.toList())
        assertEquals("transcribe", core.jobs().single().kind)
        sync.check()
        waitFor { it == SdState.Empty }
    }

    @Test
    fun `앱을 붙들어 둘 수 없으면 읽지 않는다`() {
        held = false
        val device = RingDevice()
        sync.attach(device)
        waitFor { it is SdState.Pending }
        sync.start()
        sync.check()
        Thread.sleep(200)
        waitFor { it is SdState.Pending }
        assertTrue(device.commands.isEmpty())
    }

    @Test
    fun `시계는 유닉스 초를 리틀 엔디언으로 쓴다`() =
        assertEquals(listOf<Byte>(1, 2, 0, 0), unixSeconds(513_999).toList())

    @Test
    fun `끊겼다 돌아오면 받은 곳부터 잇는다`() {
        sync.attach(Device(stopAt = 44_000))
        waitFor { it is SdState.Pending }
        sync.start()
        waitFor { it is SdState.Syncing && it.progress >= 0.5f }
        sync.detach(returning = true)
        assertEquals(SdState.Failed(SdFailureReason.DISCONNECTED), waitFor { it is SdState.Failed })

        val back = Device()
        sync.attach(back)
        waitFor { it == SdState.Done }
        assertEquals(44_000, ByteBuffer.wrap(back.commands.first().toByteArray(), 2, 4).int)
    }

    @Test(timeout = 20_000)
    fun `취소하면 정지 명령을 보내고 기기의 녹음을 남긴다`() {
        val device = Device(stopAt = 440)
        sync.attach(device)
        waitFor { it is SdState.Pending }
        sync.start()
        waitFor { it is SdState.Syncing }
        sync.cancel()
        waitFor { it is SdState.Pending }
        while (device.commands.size < 2) Thread.sleep(5)
        sync.detach(returning = true)
        // 취소한 전송은 다시 붙어도 저절로 시작하지 않는다.
        waitFor { it == SdState.Unavailable }
        assertEquals(listOf<Byte>(0, 3), device.commands.map { it[0] })
        assertEquals(88_000, device.total)
    }

    @Test
    fun `기기 오류는 지우지 않고 실패로 남고 다시 시작할 수 있다`() {
        val device = Device().apply { status = 9 }
        sync.attach(device)
        waitFor { it is SdState.Pending }
        sync.start()
        assertEquals(SdState.Failed(SdFailureReason.DEVICE), waitFor { it is SdState.Failed })
        assertEquals(listOf<Byte>(0, 3), device.commands.map { it[0] })
        device.status = 100
        sync.start()
        waitFor { it == SdState.Done }
    }

    @Test
    fun `기기만 비우면 받다 만 것을 잊고 다음 녹음을 처음부터 받는다`() {
        val device = Device(stopAt = 44_000)
        sync.attach(device)
        waitFor { it is SdState.Pending }
        sync.start()
        waitFor { it is SdState.Syncing && it.progress >= 0.5f }
        sync.clear() // 옮기는 중에는 비우지 않는다.
        sync.detach(returning = false)
        waitFor { it == SdState.Unavailable }
        sync.attach(device)
        waitFor { it is SdState.Pending }
        assertEquals(88_000, device.total)

        sync.clear()
        waitFor { it == SdState.Empty }
        assertEquals(listOf<Byte>(1, 1, 0, 0, 0, 0), device.commands.first { it[0] == 1.toByte() })
        assertTrue(core.recordings().isEmpty())
        // 크기가 같아도 새 녹음이다.
        val next = Device()
        sync.attach(next)
        waitFor { it is SdState.Pending }
        sync.start()
        waitFor { it == SdState.Done }
        assertEquals(0, ByteBuffer.wrap(next.commands.first { it[0] == 0.toByte() }.toByteArray(), 2, 4).int)
    }

    @Test
    fun `남은 시간은 이번에 받은 속도로 센다`() {
        assertEquals(30, secondsLeft(10_000, 0f, 0.25f))
        // 절반에서 이어받았다. 앞서 받은 몫을 이번 속도로 치지 않는다.
        assertEquals(10, secondsLeft(10_000, 0.5f, 0.75f))
        assertEquals(0, secondsLeft(10_000, 0f, 1f))
        assertEquals(null, secondsLeft(0, 0f, 0.5f))
        assertEquals(null, secondsLeft(10_000, 0.5f, 0.5f))
    }

    @Test
    fun `모르는 코덱은 옮기지 않는다`() {
        val device = Device(codec = 1u)
        sync.attach(device)
        assertEquals(SdState.Failed(SdFailureReason.UNSUPPORTED_CODEC), waitFor { it is SdState.Failed })
        sync.start()
        sync.check()
        waitFor { it is SdState.Failed }
        assertTrue(device.commands.isEmpty())
    }
}
