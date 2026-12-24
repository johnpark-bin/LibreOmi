package org.libreomi.app.ui

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialExpressiveTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.LineBreak
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/*
 * 색, 모서리, 간격은 여기에만 적고 화면은 이름으로 쓴다. 기준과 이유는 docs/11-ui-guide.md에 있다.
 * 색은 앱의 보라(#6C5CE7)에서 뽑은 Material 3 색조다. 대비는 ThemeTest가 확인한다.
 */
val LightColors = lightColorScheme(
    primary = Color(0xFF5341CD),
    onPrimary = Color.White,
    primaryContainer = Color(0xFFE4DFFF),
    onPrimaryContainer = Color(0xFF3A22B5),
    inversePrimary = Color(0xFFC6BFFF),
    secondary = Color(0xFF5F5C71),
    onSecondary = Color.White,
    secondaryContainer = Color(0xFFE4DFF9),
    onSecondaryContainer = Color(0xFF474459),
    tertiary = Color(0xFF7B5266),
    onTertiary = Color.White,
    tertiaryContainer = Color(0xFFFFD8E8),
    onTertiaryContainer = Color(0xFF613B4E),
    error = Color(0xFFBA1A1A),
    onError = Color.White,
    errorContainer = Color(0xFFFFDAD6),
    onErrorContainer = Color(0xFF93000A),
    background = Color(0xFFFCF8FF),
    onBackground = Color(0xFF1C1B20),
    surface = Color(0xFFFCF8FF),
    onSurface = Color(0xFF1C1B20),
    surfaceVariant = Color(0xFFE5E1EC),
    onSurfaceVariant = Color(0xFF47464F),
    surfaceTint = Color(0xFF5341CD),
    inverseSurface = Color(0xFF313036),
    inverseOnSurface = Color(0xFFF4EFF7),
    outline = Color(0xFF787680),
    outlineVariant = Color(0xFFC9C5D0),
    surfaceBright = Color(0xFFFCF8FF),
    surfaceDim = Color(0xFFDDD8E0),
    surfaceContainerLowest = Color.White,
    surfaceContainerLow = Color(0xFFF6F2FA),
    surfaceContainer = Color(0xFFF1ECF4),
    surfaceContainerHigh = Color(0xFFEBE6EF),
    surfaceContainerHighest = Color(0xFFE5E1E9),
)

val DarkColors = darkColorScheme(
    primary = Color(0xFFC6BFFF),
    onPrimary = Color(0xFF2E295F),
    primaryContainer = Color(0xFF3D2BA8),
    onPrimaryContainer = Color(0xFFE4DFFF),
    inversePrimary = Color(0xFF5341CD),
    secondary = Color(0xFFC8C3DC),
    onSecondary = Color(0xFF302E41),
    secondaryContainer = Color(0xFF474459),
    onSecondaryContainer = Color(0xFFE4DFF9),
    tertiary = Color(0xFFECB8CF),
    onTertiary = Color(0xFF482537),
    tertiaryContainer = Color(0xFF613B4E),
    onTertiaryContainer = Color(0xFFFFD8E8),
    error = Color(0xFFFFB4AB),
    onError = Color(0xFF690005),
    errorContainer = Color(0xFF93000A),
    onErrorContainer = Color(0xFFFFDAD6),
    background = Color(0xFF131318),
    onBackground = Color(0xFFE5E1E9),
    surface = Color(0xFF131318),
    onSurface = Color(0xFFE5E1E9),
    surfaceVariant = Color(0xFF47464F),
    onSurfaceVariant = Color(0xFFC9C5D0),
    surfaceTint = Color(0xFFC6BFFF),
    inverseSurface = Color(0xFFE5E1E9),
    inverseOnSurface = Color(0xFF313036),
    outline = Color(0xFF928F99),
    outlineVariant = Color(0xFF47464F),
    surfaceBright = Color(0xFF3A383E),
    surfaceDim = Color(0xFF131318),
    surfaceContainerLowest = Color(0xFF0E0E13),
    surfaceContainerLow = Color(0xFF1C1B20),
    surfaceContainer = Color(0xFF201F25),
    surfaceContainerHigh = Color(0xFF2A292F),
    surfaceContainerHighest = Color(0xFF35343A),
)

private val ColorScheme.isLight get() = surface.luminance() > 0.5f

/** Material에 없는 상태 색. 늘 문구나 아이콘과 함께 쓴다. */
val ColorScheme.ok get() = if (isLight) Color(0xFF1B6E2D) else Color(0xFF7EDB8A)
val ColorScheme.warn get() = if (isLight) Color(0xFF8A5100) else Color(0xFFFFB95C)
val ColorScheme.warnContainer get() = if (isLight) Color(0xFFFFDDB8) else Color(0xFF5B3A00)
val ColorScheme.onWarnContainer get() = if (isLight) Color(0xFF4A2A00) else Color(0xFFFFDDB8)

/** 녹음 중 표시와 멈춤 버튼에만 쓴다. */
val ColorScheme.recording get() = Color(0xFFC62828)
val ColorScheme.onRecording get() = Color.White

/** 화자 배지. 다섯 색을 돌려 쓰고 글자는 늘 [OnSpeaker]다. */
val SpeakerColors = listOf(
    Color(0xFFB3A9FF),
    Color(0xFF7ED08A),
    Color(0xFFFFB95C),
    Color(0xFF6CC9F5),
    Color(0xFFF7A1C0),
)
val OnSpeaker = Color(0xFF1C1B20)

/** 간격. 다른 값이 필요하면 가장 가까운 것을 쓴다. */
object Space {
    /** 한 묶음 안에서 나뉜 줄 사이. */
    val hair = 2.dp
    val xs = 4.dp
    val s = 8.dp
    val m = 12.dp
    val l = 16.dp
    val xl = 32.dp
}

object Sizes {
    /** 누를 수 있는 것의 가장 작은 크기. */
    val touch = 48.dp
    val mainButton = 56.dp
    val line = 56.dp
    val iconSmall = 20.dp
    val icon = 24.dp
    val iconLarge = 40.dp
    val badge = 32.dp
    val hero = 88.dp

    /** 넓은 창에서도 글줄이 길어지지 않게 하는 내용의 너비. */
    val content = 640.dp
    val bubble = 320.dp

    /** 이 너비부터 하단 탭 대신 옆 레일을 쓴다. Material의 medium 구간이다. */
    val wideWindow = 600.dp
}

/** 묶음 안에서 나뉜 줄의 모서리. 묶음의 바깥은 `shapes.large`다. */
val InnerCorner = 4.dp

/** 한국어를 낱말 가운데서 끊지 않는다. Android 13부터 듣고 그 전에는 시스템 기본대로 끊는다. */
private val words = LineBreak.Paragraph.copy(wordBreak = LineBreak.WordBreak.Phrase)

private fun TextStyle.app(weight: FontWeight? = fontWeight) = copy(fontWeight = weight, lineBreak = words)

private val type = Typography().run {
    copy(
        headlineSmall = headlineSmall.app(FontWeight.W600),
        titleLarge = titleLarge.app(FontWeight.W600),
        titleMedium = titleMedium.app(FontWeight.W600),
        titleSmall = titleSmall.app(FontWeight.W600),
        bodyLarge = bodyLarge.app(),
        bodyMedium = bodyMedium.app(),
        labelLarge = labelLarge.app(FontWeight.W600).copy(fontSize = 16.sp),
    )
}

/** 시스템의 밝기 설정을 따른다. 움직임은 Expressive 기본값이고, 시스템에서 애니메이션을 끄면 함께 꺼진다. */
@Composable
fun LibreOmiTheme(content: @Composable () -> Unit) = MaterialExpressiveTheme(
    colorScheme = if (isSystemInDarkTheme()) DarkColors else LightColors,
    typography = type,
    shapes = Shapes(
        extraSmall = RoundedCornerShape(12.dp),
        small = RoundedCornerShape(12.dp),
        medium = RoundedCornerShape(16.dp),
        large = RoundedCornerShape(24.dp),
    ),
    content = content,
)
