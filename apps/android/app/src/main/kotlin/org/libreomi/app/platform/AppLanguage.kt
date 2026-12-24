package org.libreomi.app.platform

import android.app.LocaleManager
import android.content.Context
import android.os.Build
import android.os.LocaleList
import androidx.annotation.RequiresApi
import androidx.core.content.edit
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.libreomi.app.AppData

/**
 * 앱 설정의 표시 언어와 시스템 설정의 앱별 언어를 한 값으로 맞춘다. 나중에 바꾼 쪽을 따른다. 앱별 언어는
 * Android 13부터 있고, 그 아래에서는 앱 설정만 쓴다.
 */
class AppLanguage(private val context: Context, private val data: AppData) {
    private val store = context.getSharedPreferences("language", Context.MODE_PRIVATE)
    private val lock = Mutex()

    /** 마지막으로 맞춘 값. 맞춘 적이 없으면 null. */
    private var known: String?
        get() = store.getString("known", null)
        set(value) = store.edit { putString("known", value) }

    suspend fun follow() {
        if (Build.VERSION.SDK_INT < 33) return
        // 처음 한 번은 앱에서 이미 고른 언어를 시스템에 알린다. 그 뒤로는 시스템에서 바뀐 것을 먼저 받는다.
        if (known != null || data.settings.value.appLanguage.isEmpty()) pull()
        data.settings.map { it.appLanguage }.distinctUntilChanged().collect { language ->
            lock.withLock {
                if (language != known) {
                    known = language
                    if (readSystem() != language) manager().applicationLocales = LocaleList.forLanguageTags(language)
                }
            }
        }
    }

    /** 시스템에서 언어가 바뀌었을 수 있을 때 부른다. 앱이 바꾼 값이 돌아온 것이면 아무것도 하지 않는다. */
    suspend fun pull() {
        if (Build.VERSION.SDK_INT < 33) return
        lock.withLock {
            val now = readSystem()
            if (now == known) return
            data.updateSettings { copy(appLanguage = now) }
            known = now
        }
    }

    @RequiresApi(33)
    private fun manager() = context.getSystemService(LocaleManager::class.java)

    /** `ko-KR`처럼 지역이 붙어 와도 언어만 본다. 고르지 않았으면 빈 값이고 시스템 언어를 따른다. */
    @RequiresApi(33)
    private fun readSystem(): String = manager().applicationLocales.let { if (it.isEmpty) "" else it[0].language }
}
