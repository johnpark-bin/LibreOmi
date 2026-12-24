package org.libreomi.app.platform

import android.app.LocaleConfig
import android.app.LocaleManager
import android.os.LocaleList
import androidx.test.core.app.ApplicationProvider
import androidx.test.filters.SdkSuppress
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Test
import org.libreomi.app.App

/** 앱별 언어는 Android 13부터 있다. */
@SdkSuppress(minSdkVersion = 33)
class AppLanguageTest {
    private val app = ApplicationProvider.getApplicationContext<App>()
    private val data = app.graph.data
    private val manager = app.getSystemService(LocaleManager::class.java)

    @After
    fun followSystem() = choose("")

    /** 앱 설정에서 고르고 시스템에 닿을 때까지 기다린다. */
    private fun choose(language: String) = runBlocking {
        data.updateSettings { copy(appLanguage = language) }
        withTimeout(10_000) { while (manager.applicationLocales.toLanguageTags() != language) kotlinx.coroutines.delay(50) }
    }

    @Test
    fun theSystemKnowsTheLanguagesOfTheApp() {
        val offered = LocaleConfig(app).supportedLocales!!
        assertEquals(setOf("en", "ko"), (0 until offered.size()).map { offered[it].language }.toSet())
    }

    @Test
    fun eitherSettingChangesTheOther() = runBlocking {
        choose("en")
        for (language in listOf("ko-KR", "")) {
            // 시스템 설정에서 고른 것과 같은 길이다.
            manager.applicationLocales = LocaleList.forLanguageTags(language)
            withTimeout(10_000) { data.settings.first { it.appLanguage == language.substringBefore('-') } }
        }
        choose("ko")
    }
}
