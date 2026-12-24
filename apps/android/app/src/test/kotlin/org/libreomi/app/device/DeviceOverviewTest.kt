package org.libreomi.app.device

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import uniffi.libreomi.DeviceStatus
import uniffi.libreomi.DeviceStorage

class DeviceOverviewTest {
    private val states = MutableStateFlow(DeviceState(id = "a"))
    private val storages = MutableStateFlow<DeviceStorage?>(null)
    private val transfers = MutableStateFlow<SdState>(SdState.Unavailable)
    private val kept = mutableMapOf<String, DeviceStatus>()
    private var saves = 0
    private var now = 1_000L
    private var shown = DeviceOverview()

    private val storage = DeviceStorage(444_000uL, 100u, 4_440_000uL, 1_000u, true)

    private fun info(hasStorage: Boolean) = DeviceInfo("", "", "", "", 247, 21, true, hasStorage, null, null)

    private fun connected(id: String = "a", battery: Int? = 80, hasStorage: Boolean = true) =
        DeviceState(DeviceLink.CONNECTED, id, "Omi", info(hasStorage), battery)

    private fun watch(test: suspend TestScope.() -> Unit) = runTest {
        backgroundScope.launch {
            overviews(states, storages, transfers, { kept[it] }, { saves++; kept[states.value.id] = it }, { now }).collect { shown = it }
        }
        runCurrent()
        test()
    }

    @Test
    fun `끊긴 뒤에는 마지막 값과 끊긴 때를 보인다`() = watch {
        assertNull(shown.checkedAt)
        states.value = connected()
        storages.value = storage
        runCurrent()
        assertEquals(DeviceOverview(DeviceLink.CONNECTED, 80, storage, SdState.Unavailable, 1_000), shown)

        now = 9_000
        storages.value = null
        states.value = DeviceState(DeviceLink.RECONNECTING, "a", "Omi")
        runCurrent()
        assertEquals(DeviceOverview(DeviceLink.RECONNECTING, 80, storage, SdState.Unavailable, 9_000), shown)

        // 기다리는 동안에는 시각이 그대로다.
        now = 20_000
        states.value = DeviceState(id = "a")
        runCurrent()
        assertEquals(9_000L, shown.checkedAt)
    }

    @Test
    fun `남긴 값으로 시작하고 같은 값은 다시 쓰지 않는다`() = watch {
        kept["b"] = DeviceStatus(5, 40u, storage)
        states.value = DeviceState(id = "b")
        runCurrent()
        assertEquals(DeviceOverview(battery = 40, storage = storage, checkedAt = 5), shown)
        states.value = connected("b", battery = 40)
        storages.value = storage
        runCurrent()
        transfers.value = SdState.Syncing(0.5f)
        runCurrent()
        assertEquals(0, saves)
        assertEquals(SdState.Syncing(0.5f), shown.transfer)
    }

    @Test
    fun `다른 기기의 값을 이어받지 않는다`() = watch {
        kept["a"] = DeviceStatus(5, 40u, storage)
        states.value = DeviceState(DeviceLink.CONNECTING, "b")
        runCurrent()
        assertNull(shown.battery)
        states.value = connected("b", battery = null)
        runCurrent()
        assertEquals(null to null, shown.battery to shown.storage)
    }

    @Test
    fun `저장소가 없는 기기는 용량이 없다`() = watch {
        kept["a"] = DeviceStatus(5, 40u, storage)
        states.value = connected(hasStorage = false)
        runCurrent()
        assertNull(shown.storage)
    }
}
