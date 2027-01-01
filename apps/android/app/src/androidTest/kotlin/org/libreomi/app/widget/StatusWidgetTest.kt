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
import android.widget.ProgressBar
import android.widget.RemoteViews
import android.widget.TextView
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.libreomi.app.R
import org.libreomi.app.widget.WidgetState.Button
import org.libreomi.app.widget.WidgetState.Phase
import uniffi.weft.Source

/** 홈 화면이 하는 것처럼 3종 위젯을 그려 본다. 그림은 캐시 폴더의 `widget/`에 남아 눈으로도 볼 수 있다. */
class StatusWidgetTest {
    private val app = InstrumentationRegistry.getInstrumentation().targetContext

    private val busy = WidgetState(
        phase = Phase.LISTENING,
        source = Source.OMI,
        hasDevice = true,
        connected = true,
        battery = 82,
        backlogSeconds = 754,
        held = 2,
        button = Button.TURN_OFF,
        active = 1,
        queued = 3,
        completed = 2,
        progressPct = 42,
        etaSeconds = 95,
    )

    private fun draw(
        name: String,
        width: Int,
        height: Int,
        dark: Boolean = false,
        scale: Float = 1f,
        build: (Context, Bundle) -> RemoteViews,
    ): View {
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
            view = build(context, options).apply(context, parent)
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

    private fun drawStatus(name: String, state: WidgetState, width: Int, height: Int, language: String, dark: Boolean = false, scale: Float = 1f) =
        draw(name, width, height, dark, scale) { ctx, opt -> statusViews(ctx, state, language, opt) }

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
        val view = drawStatus("tall", busy, 320, 130, "ko")
        assertEquals(
            listOf("듣는 중", "Omi", "진행 1 · 대기 3 · 보류 2", "밀린 녹음 12분 34초", "Omi 배터리 82%"),
            texts(view).map { it.text.toString() },
        )
        assertFits(view)
        assertFits(drawStatus("tall-dark", busy, 320, 130, "en", dark = true))
        assertFits(drawStatus("tall-large", busy, 320, 130, "en", scale = 2f))
    }

    @Test
    fun aShortWidgetKeepsSourceBadgeAndQueueSummary() {
        val view = drawStatus("short", busy, 250, 60, "ko")
        assertEquals(listOf("듣는 중", "Omi", "진행 1 · 대기 3 · 보류 2"), texts(view).map { it.text.toString() })
        assertFits(view)
        val away = busy.copy(
            phase = Phase.OFF,
            source = null,
            connected = false,
            checkedAt = System.currentTimeMillis(),
            backlogSeconds = null,
            held = 0,
            active = 0,
            queued = 0,
            completed = 0,
            progressPct = null,
            etaSeconds = null,
            button = Button.TURN_ON,
        )
        assertFits(drawStatus("short-off", away, 320, 60, "ko"))
        assertFits(drawStatus("short-large", away, 320, 80, "en", scale = 1.5f))
        assertFits(drawStatus("problem", away.copy(phase = Phase.PROBLEM), 320, 60, "en", dark = true))
    }

    @Test
    fun aNarrowWidgetKeepsOnlyTheButtonAndSaysTheState() {
        val view = drawStatus("narrow", busy, 60, 60, "ko")
        assertTrue(texts(view).isEmpty())
        val button = view.findViewById<View>(R.id.widget_off)
        assertEquals("듣는 중. Omi. 녹음 끄기", button.contentDescription)
        assertEquals(View.GONE, view.findViewById<View>(R.id.widget_on).visibility)
        assertTrue(button.width >= 48 * app.resources.displayMetrics.density)
    }

    @Test
    fun queueWidgetShowsProgressCountsAndHeldState() {
        val activeView = draw("queue-active", 280, 110) { ctx, opt -> queueViews(ctx, busy, "ko", opt) }
        assertEquals(View.VISIBLE, activeView.findViewById<ProgressBar>(R.id.widget_queue_progress).visibility)
        assertEquals(42, activeView.findViewById<ProgressBar>(R.id.widget_queue_progress).progress)
        assertFits(activeView)
        assertFits(draw("queue-short", 250, 60) { ctx, opt -> queueViews(ctx, busy, "ko", opt) })
        assertFits(draw("queue-dark", 280, 110, dark = true) { ctx, opt -> queueViews(ctx, busy, "en", opt) })
        assertFits(draw("queue-large", 320, 130, scale = 2f) { ctx, opt -> queueViews(ctx, busy, "en", opt) })

        val heldOnly = busy.copy(active = 0, queued = 0, completed = 0, progressPct = null, etaSeconds = null, held = 2)
        val heldView = draw("queue-held", 280, 110) { ctx, opt -> queueViews(ctx, heldOnly, "ko", opt) }
        assertEquals(View.GONE, heldView.findViewById<ProgressBar>(R.id.widget_queue_progress).visibility)
        assertFits(heldView)

        val idle = heldOnly.copy(held = 0)
        assertFits(draw("queue-idle", 280, 110) { ctx, opt -> queueViews(ctx, idle, "ko", opt) })
    }

    @Test
    fun quickRecordWidgetFitsCompactAndWideSizes() {
        val phoneIdle = busy.copy(phase = Phase.IDLE, source = null, inputSource = Source.PHONE_MIC, micAllowed = true, button = Button.TURN_ON)
        val compact = draw("quick-compact", 60, 60) { ctx, opt -> quickRecordViews(ctx, phoneIdle, "ko", opt) }
        assertTrue(compact.findViewById<View>(R.id.widget_on).width >= 48 * app.resources.displayMetrics.density)
        assertEquals(View.GONE, compact.findViewById<View>(R.id.widget_quick_source).visibility)

        val wide = draw("quick-wide", 130, 60, dark = true) { ctx, opt -> quickRecordViews(ctx, phoneIdle, "en", opt) }
        assertFits(wide)
        assertFits(draw("quick-listening", 140, 64) { ctx, opt -> quickRecordViews(ctx, busy, "ko", opt) })
        assertFits(draw("quick-tall", 80, 96) { ctx, opt -> quickRecordViews(ctx, phoneIdle, "ko", opt) })
    }
}
