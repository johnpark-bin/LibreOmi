package org.libreomi.app.platform

import android.app.Activity
import android.app.Application
import android.os.Bundle
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/** 화면이 보이는지. 서비스 시작 제한과 알림을 낼지를 이것으로 정한다. */
class AppForeground(app: Application) : Application.ActivityLifecycleCallbacks {
    private var started = 0
    private val current = MutableStateFlow(false)
    val visible: StateFlow<Boolean> = current.asStateFlow()

    init {
        app.registerActivityLifecycleCallbacks(this)
    }

    override fun onActivityStarted(activity: Activity) {
        current.value = ++started > 0
    }

    override fun onActivityStopped(activity: Activity) {
        current.value = --started > 0
    }

    override fun onActivityCreated(activity: Activity, savedInstanceState: Bundle?) = Unit
    override fun onActivityResumed(activity: Activity) = Unit
    override fun onActivityPaused(activity: Activity) = Unit
    override fun onActivitySaveInstanceState(activity: Activity, outState: Bundle) = Unit
    override fun onActivityDestroyed(activity: Activity) = Unit
}
