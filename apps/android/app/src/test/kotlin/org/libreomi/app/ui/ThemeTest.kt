package org.libreomi.app.ui

import androidx.compose.material3.ColorScheme
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import org.junit.Assert.assertTrue
import org.junit.Test

/** 글자는 4.5:1, 뜻이 있는 도형은 3:1을 지킨다. */
class ThemeTest {
    private fun contrast(a: Color, b: Color): Float {
        val (dark, light) = listOf(a.luminance(), b.luminance()).sorted()
        return (light + 0.05f) / (dark + 0.05f)
    }

    private fun texts(scheme: ColorScheme) = scheme.run {
        val cards = listOf(surface, surfaceContainer, surfaceContainerHigh)
        cards.flatMap { card -> listOf(onSurface, onSurfaceVariant, primary, error, ok, warn).map { it to card } } + listOf(
            onPrimary to primary,
            onPrimaryContainer to primaryContainer,
            onSecondaryContainer to secondaryContainer,
            onError to error,
            onErrorContainer to errorContainer,
            onWarnContainer to warnContainer,
            onSearchHighlight to searchHighlight,
            onSearchActiveHighlight to searchActiveHighlight,
            onRecording to recording,
            inverseOnSurface to inverseSurface,
            inversePrimary to inverseSurface,
            onSurface to calendarInMonth,
            onSurfaceVariant to calendarOutOfMonth,
            onSurfaceVariant to surfaceContainerLow,
            primary to primaryContainer,
            warn to surfaceContainerLow,
            onCalendarBadgeMuted to calendarBadgeMuted,
            onOk to ok,
        ) + SpeakerColors.map { OnSpeaker to it }
    }

    @Test
    fun textStandsOutInBothThemes() {
        for ((name, scheme) in listOf("light" to LightColors, "dark" to DarkColors)) {
            for ((text, back) in texts(scheme)) {
                assertTrue("$name $text on $back: ${contrast(text, back)}", contrast(text, back) >= 4.5f)
            }
        }
    }

    @Test
    fun theStopButtonStandsOutFromTheScreen() {
        for (scheme in listOf(LightColors, DarkColors)) {
            assertTrue(contrast(scheme.recording, scheme.surface) >= 3f)
            assertTrue(contrast(scheme.todayRing, scheme.calendarInMonth) >= 3f)
            assertTrue(contrast(scheme.todayRing, scheme.calendarOutOfMonth) >= 3f)
            assertTrue(contrast(scheme.todayRing, scheme.primaryContainer) >= 3f)
        }
    }
}
