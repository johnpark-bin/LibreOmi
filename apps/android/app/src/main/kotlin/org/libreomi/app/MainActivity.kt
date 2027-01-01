package org.libreomi.app

import android.content.Context
import android.content.Intent
import android.content.res.Configuration
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import org.libreomi.app.ui.LibreOmiApp
import org.libreomi.app.ui.Routes
import org.libreomi.app.ui.Services
import org.libreomi.app.ui.withLanguage
import org.libreomi.app.widget.WIDGET_SOURCE_PHONE_MIC
import uniffi.weft.Source

/** 최근 앱(히스토리) 복귀가 아니고 휴대폰 마이크 요청일 때만 포그라운드 시작 소스로 해석한다. */
internal fun resolveLaunchStartSource(rawSource: String?, flags: Int): Source? {
    if ((flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) != 0) return null
    return rawSource
        ?.trim()
        ?.takeIf { it.equals(WIDGET_SOURCE_PHONE_MIC, ignoreCase = true) }
        ?.let { Source.PHONE_MIC }
}

/** 밖에서 온 화면 이름은 허용한 위젯 진입 경로만 받는다. */
internal fun resolveExternalRoute(rawRoute: String?): String? =
    rawRoute?.takeIf { it == Routes.LIVE || it == Routes.SD_CARD || it == Routes.QUEUE }

open class MainActivity : ComponentActivity() {
    /** 디버그 대역이 기기와 세션을 바꿔 끼운다. */
    protected open fun services(graph: AppGraph) = Services(
        data = graph.data,
        device = graph.device,
        session = graph.session,
        models = graph.models,
        vault = graph.vault,
        mcp = graph.mcp,
        diarizingConversationId = graph.diarization.activeConversationId,
        rediarizeConversation = { cid -> graph.diarization.rediarizeConversation(cid, isManual = true) },
    )

    /** 위젯에서 바로 열 화면. 한 번 열면 비운다. */
    private var requested by mutableStateOf<String?>(null)

    /** 위젯에서 포그라운드 시작을 요청한 입력 소스. 한 번 처리하면 비운다. */
    private var requestedStartSource by mutableStateOf<Source?>(null)

    /** `onConfigurationChanged`가 발생할 때마다 증가시켜 창 크기·힌지 정보를 즉시 재계산하게 한다. */
    private val _configChanges = MutableStateFlow(0L)
    val configChanges: StateFlow<Long> = _configChanges.asStateFlow()

    override fun attachBaseContext(base: Context) {
        val language = (base.applicationContext as App).graph.data.settings.value.appLanguage
        super.attachBaseContext(base.withLanguage(language))
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        // 시스템 막대의 아이콘은 밝기 설정을 따라 바뀐다.
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        if (savedInstanceState == null) {
            requested = route(intent)
            requestedStartSource = startSource(intent)
        }
        val graph = (application as App).graph
        val services = services(graph)
        lifecycleScope.launch {
            // 앱을 다시 켜지 않고 언어를 바꾼다. 화면 위치와 입력은 저장된 상태에서 되살아난다.
            graph.data.settings.map { it.appLanguage }.distinctUntilChanged().drop(1).collect { recreate() }
        }
        setContent {
            LibreOmiApp(
                services = services,
                requested = requested,
                onOpened = { requested = null },
                requestedStartSource = requestedStartSource,
                onStartSourceHandled = { requestedStartSource = null },
            )
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        requested = route(intent)
        requestedStartSource = startSource(intent)
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        _configChanges.update { it + 1L }
    }

    /** 밖에서 온 값이라 아는 화면만 연다. */
    private fun route(intent: Intent) = resolveExternalRoute(intent.getStringExtra(ROUTE))

    /** 위젯 포그라운드 시작 인텐트는 휴대폰 마이크만 허용하며 최근 앱 복귀는 무시한다. */
    private fun startSource(intent: Intent): Source? =
        resolveLaunchStartSource(
            rawSource = intent.getStringExtra(EXTRA_START_SOURCE),
            flags = intent.flags,
        )

    companion object {
        private const val ROUTE = "route"
        const val EXTRA_START_SOURCE = "start_source"

        fun intent(context: Context, route: String): Intent = Intent(context, MainActivity::class.java)
            .putExtra(ROUTE, route)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP)

        fun startSourceIntent(context: Context, source: String): Intent = intent(context, Routes.LIVE)
            .putExtra(EXTRA_START_SOURCE, source)
    }
}
