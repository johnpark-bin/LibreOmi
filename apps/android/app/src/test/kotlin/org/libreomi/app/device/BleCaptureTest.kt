package org.libreomi.app.device

import java.nio.file.Files
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancel
import org.junit.Assert.assertEquals
import org.junit.Test

class BleCaptureTest {
    @Test(timeout = 5_000)
    fun `알림 앞뒤에 연결 상태와 코덱과 MTU를 남긴다`() {
        val dir = Files.createTempDirectory("capture").toFile()
        val scope = CoroutineScope(Dispatchers.Default)
        try {
            val capture = BleCapture(dir, scope)
            capture.add("button", byteArrayOf(1)) // 시작하기 전의 것은 남기지 않는다.
            capture.start()
            capture.connected(247, 20)
            capture.add("button", byteArrayOf(9, 0, 0, 0))
            capture.stop()
            fun lines() = dir.listFiles().orEmpty().singleOrNull()?.readLines().orEmpty()
            while (lines().size < 3) Thread.sleep(5)
            assertEquals(
                listOf(
                    """{"t":0,"link":"connected","mtu":247,"codec":20}""",
                    """{"t":0,"ch":"button","b":"CQAAAA=="}""",
                    """{"t":0,"link":"disconnected"}""",
                ),
                lines().map { it.replace(Regex(""""t":\d+"""), "\"t\":0") },
            )
        } finally {
            scope.cancel()
            dir.deleteRecursively()
        }
    }
}
