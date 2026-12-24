package org.libreomi.app.ui

import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/**
 * 다크 테마 하나만 쓴다. 화면에는 색 값을 적지 않고 `MaterialTheme`에서 꺼낸다.
 *
 * 글자와 아이콘에는 밝은 보라(`primary`), 채운 버튼에는 진한 보라(`primaryContainer`)를 쓴다.
 * 진한 보라는 검은 배경 위의 글자로는 대비가 모자란다.
 */
private val colors = darkColorScheme(
    primary = Color(0xFFA29BFE),
    onPrimary = Color(0xFF1B1530),
    primaryContainer = Color(0xFF6C5CE7),
    onPrimaryContainer = Color.White,
    secondary = Color(0xFFA29BFE),
    onSecondary = Color(0xFF1B1530),
    secondaryContainer = Color(0xFF3A3463),
    onSecondaryContainer = Color.White,
    background = Color(0xFF0A0A0A),
    onBackground = Color(0xFFF2F2F2),
    surface = Color(0xFF0A0A0A),
    onSurface = Color(0xFFF2F2F2),
    onSurfaceVariant = Color(0xFFBDBDBD),
    surfaceContainerLowest = Color(0xFF0A0A0A),
    surfaceContainerLow = Color(0xFF1E1E1E),
    surfaceContainer = Color(0xFF1E1E1E),
    surfaceContainerHigh = Color(0xFF2D2D2D),
    surfaceContainerHighest = Color(0xFF2D2D2D),
    inverseSurface = Color(0xFF2D2D2D),
    inverseOnSurface = Color(0xFFF2F2F2),
    inversePrimary = Color(0xFFA29BFE),
    outline = Color(0xFF8A8A8A),
    outlineVariant = Color(0xFF333333),
    errorContainer = Color(0xFFB3261E),
    onErrorContainer = Color.White,
)

/** 상태를 나타내는 색. 늘 문구나 아이콘과 함께 쓴다. */
val OkColor = Color(0xFF66BB6A)
val WarnColor = Color(0xFFFFB74D)

/** 화자 배지. 다섯 색을 돌려 쓴다. */
val SpeakerColors = listOf(
    Color(0xFFA29BFE),
    Color(0xFF66BB6A),
    Color(0xFFFFB74D),
    Color(0xFF4FC3F7),
    Color(0xFFF48FB1),
)

private val type = Typography().run {
    copy(
        titleLarge = titleLarge.copy(fontSize = 20.sp, fontWeight = FontWeight.W600),
        titleMedium = titleMedium.copy(fontWeight = FontWeight.W600),
        labelLarge = labelLarge.copy(fontSize = 16.sp, fontWeight = FontWeight.W600),
    )
}

@Composable
fun LibreOmiTheme(content: @Composable () -> Unit) = MaterialTheme(
    colorScheme = colors,
    typography = type,
    shapes = Shapes(
        extraSmall = RoundedCornerShape(12.dp),
        small = RoundedCornerShape(12.dp),
        medium = RoundedCornerShape(16.dp),
    ),
    content = content,
)
