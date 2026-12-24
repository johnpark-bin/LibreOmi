package org.libreomi.app

import android.content.Context
import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import org.libreomi.app.ui.LibreOmiApp
import org.libreomi.app.ui.Routes
import org.libreomi.app.ui.Services
import org.libreomi.app.ui.withLanguage

open class MainActivity : ComponentActivity() {
    /** 디버그 대역이 기기와 세션을 바꿔 끼운다. */
    protected open fun services(graph: AppGraph) =
        Services(graph.data, graph.device, graph.session, graph.models, graph.vault, graph.mcp)

    /** 위젯에서 바로 열 화면. 한 번 열면 비운다. */
    private var requested by mutableStateOf<String?>(null)

    override fun attachBaseContext(base: Context) {
        val language = (base.applicationContext as App).graph.data.settings.value.appLanguage
        super.attachBaseContext(base.withLanguage(language))
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        // 시스템 막대의 아이콘은 밝기 설정을 따라 바뀐다.
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        if (savedInstanceState == null) requested = route(intent)
        val graph = (application as App).graph
        val services = services(graph)
        lifecycleScope.launch {
            // 앱을 다시 켜지 않고 언어를 바꾼다. 화면 위치와 입력은 저장된 상태에서 되살아난다.
            graph.data.settings.map { it.appLanguage }.distinctUntilChanged().drop(1).collect { recreate() }
        }
        setContent { LibreOmiApp(services, requested) { requested = null } }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        requested = route(intent)
    }

    /** 밖에서 온 값이라 아는 화면만 연다. */
    private fun route(intent: Intent) = intent.getStringExtra(ROUTE)?.takeIf { it == Routes.LIVE || it == Routes.SD_CARD }

    companion object {
        private const val ROUTE = "route"

        fun intent(context: Context, route: String): Intent = Intent(context, MainActivity::class.java)
            .putExtra(ROUTE, route)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP)
    }
}
