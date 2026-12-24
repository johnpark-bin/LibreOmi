package org.libreomi.app

import android.content.Context
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import org.libreomi.app.ui.LibreOmiApp
import org.libreomi.app.ui.Services
import org.libreomi.app.ui.withLanguage

open class MainActivity : ComponentActivity() {
    /** 디버그 대역이 기기와 세션을 바꿔 끼운다. */
    protected open fun services(graph: AppGraph) =
        Services(graph.data, graph.device, graph.session, graph.models, graph.vault)

    override fun attachBaseContext(base: Context) {
        val language = (base.applicationContext as App).graph.data.settings.value.appLanguage
        super.attachBaseContext(base.withLanguage(language))
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        // 시스템 막대의 아이콘은 밝기 설정을 따라 바뀐다.
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        val graph = (application as App).graph
        val services = services(graph)
        lifecycleScope.launch {
            // 앱을 다시 켜지 않고 언어를 바꾼다. 화면 위치와 입력은 저장된 상태에서 되살아난다.
            graph.data.settings.map { it.appLanguage }.distinctUntilChanged().drop(1).collect { recreate() }
        }
        setContent { LibreOmiApp(services) }
    }
}
