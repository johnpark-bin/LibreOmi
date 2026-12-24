package org.libreomi.app.widget

import android.appwidget.AppWidgetManager
import android.content.Context
import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.Canvas
import android.os.Bundle
import android.view.View
import android.view.ViewGroup
import android.widget.FrameLayout
import android.widget.TextView
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.libreomi.app.R
import org.libreomi.app.widget.WidgetState.Button
import org.libreomi.app.widget.WidgetState.Phase
import uniffi.libreomi.Source

/** 홈 화면이 하는 것처럼 위젯을 그려 본다. 그림은 캐시 폴더의 `widget/`에 남아 눈으로도 볼 수 있다. */
class StatusWidgetTest {
    private val app = InstrumentationRegistry.getInstrumentation().targetContext

    private val busy = WidgetState(
        Phase.LISTENING, Source.OMI, hasDevice = true, connected = true, battery = 82,
        backlogSeconds = 754, held = 2, button = Button.TURN_OFF,
    )

    private fun draw(name: String, state: WidgetState, width: Int, height: Int, language: String, dark: Boolean = false, scale: Float = 1f): View {
        val config = Configuration(app.resources.configuration).apply {
            fontScale = scale
            uiMode = if (dark) Configuration.UI_MODE_NIGHT_YES else Configuration.UI_MODE_NIGHT_NO
        }
        val context: Context = app.createConfigurationContext(config)
        val options = Bundle().apply {
            putInt(AppWidgetManager.OPTION_APPWIDGET_MIN_WIDTH, width)
            putInt(AppWidgetManager.OPTION_APPWIDGET_MAX_HEIGHT, height)
        }
        lateinit var view: View
        InstrumentationRegistry.getInstrumentation().runOnMainSync {
            val parent = FrameLayout(context)
            view = statusViews(context, state, language, options).apply(context, parent)
            parent.addView(view)
            val density = context.resources.displayMetrics.density
            val (w, h) = (width * density).toInt() to (height * density).toInt()
            parent.measure(View.MeasureSpec.makeMeasureSpec(w, View.MeasureSpec.EXACTLY), View.MeasureSpec.makeMeasureSpec(h, View.MeasureSpec.EXACTLY))
            parent.layout(0, 0, w, h)
            val bitmap = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
            parent.draw(Canvas(bitmap))
            app.cacheDir.resolve("widget").apply { mkdirs() }.resolve("$name.png").outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
        }
        return view
    }

    private fun texts(view: View): List<TextView> = when {
        view.visibility != View.VISIBLE -> emptyList()
        view is TextView -> listOf(view)
        view is ViewGroup -> (0 until view.childCount).flatMap { texts(view.getChildAt(it)) }
        else -> emptyList()
    }

    /** 글이 위아래로 잘리지 않고 위젯 안에 있다. */
    private fun assertFits(view: View) {
        for (text in texts(view)) {
            assertTrue("${text.text}", text.height >= text.lineHeight && text.top >= 0 && text.bottom <= (text.parent as View).height)
        }
    }

    @Test
    fun aTallWidgetShowsEverything() {
        val view = draw("tall", busy, 320, 130, "ko")
        assertEquals(listOf("듣는 중", "Omi 배터리 82%", "밀린 녹음 12분 34초", "멈춘 작업 2개"), texts(view).map { it.text.toString() })
        assertFits(view)
        assertFits(draw("tall-dark", busy, 320, 130, "en", dark = true))
        assertFits(draw("tall-large", busy, 320, 130, "en", scale = 2f))
    }

    @Test
    fun aShortWidgetShowsWhatNeedsAttention() {
        val view = draw("short", busy, 250, 60, "ko")
        assertEquals(listOf("듣는 중", "밀린 녹음 12분 34초"), texts(view).map { it.text.toString() })
        assertFits(view)
        val away = busy.copy(
            phase = Phase.OFF, source = null, connected = false, checkedAt = System.currentTimeMillis(),
            backlogSeconds = null, held = 0, button = Button.TURN_ON,
        )
        assertFits(draw("short-off", away, 320, 60, "ko"))
        assertFits(draw("short-large", away, 320, 80, "en", scale = 1.5f))
        assertFits(draw("problem", away.copy(phase = Phase.PROBLEM), 320, 60, "en", dark = true))
    }

    @Test
    fun aNarrowWidgetKeepsOnlyTheButtonAndSaysTheState() {
        val view = draw("narrow", busy, 60, 60, "ko")
        assertTrue(texts(view).isEmpty())
        val button = view.findViewById<View>(R.id.widget_off)
        assertEquals("듣는 중. 녹음 끄기", button.contentDescription)
        assertEquals(View.GONE, view.findViewById<View>(R.id.widget_on).visibility)
        assertTrue(button.width >= 48 * app.resources.displayMetrics.density)
    }
}
