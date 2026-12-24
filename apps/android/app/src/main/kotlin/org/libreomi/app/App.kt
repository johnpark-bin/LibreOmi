package org.libreomi.app

import android.app.Application
import android.content.res.Configuration
import kotlinx.coroutines.launch

class App : Application() {
    lateinit var graph: AppGraph
        private set

    override fun onCreate() {
        super.onCreate()
        // ponytail: DB와 네이티브 라이브러리를 시작할 때 바로 연다. 첫 화면이 눈에 띄게 늦어지면 미룬다.
        graph = AppGraph(this)
        graph.start()
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        graph.scope.launch { graph.language.pull() }
    }
}
