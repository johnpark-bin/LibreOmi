package org.libreomi.app.demo

import android.os.Bundle
import kotlinx.coroutines.launch
import org.libreomi.app.App
import org.libreomi.app.AppGraph
import org.libreomi.app.MainActivity
import org.libreomi.app.ui.Services
import uniffi.weft.ImportMode

/**
 * 기기, 세션, 모델만 대역으로 바꾼 앱. 데이터와 설정은 진짜 코어를 쓴다. 디버그 빌드에만 있다.
 *
 * `--ez seed true`는 지어낸 기록을 넣고, `--ez fail true`는 대역이 실패하게 한다.
 * `--ez mcp true`는 Tailscale 없이 이 기기 안(127.0.0.1)에 MCP를 열 수 있게 한다.
 */
class DemoActivity : MainActivity() {
    override fun services(graph: AppGraph) =
        Services(graph.data, DemoDevice, DemoSession, DemoModels, graph.vault, graph.mcp)

    override fun onCreate(savedInstanceState: Bundle?) {
        Demo.fail = intent.getBooleanExtra("fail", false)
        if (intent.getBooleanExtra("full_models", false)) {
            DemoModels.showTinyAsr = true
            DemoModels.showOfflineStt = true
            DemoModels.showDiarization = true
        }
        if (savedInstanceState == null && intent.getBooleanExtra("seed", false)) {
            val graph = (application as App).graph
            graph.scope.launch { graph.data.io { importBackup(demoBackup(System.currentTimeMillis()), ImportMode.REPLACE) } }
        }
        if (intent.getBooleanExtra("mcp", false)) (application as App).graph.mcp.address.value = "127.0.0.1"
        super.onCreate(savedInstanceState)
    }
}
