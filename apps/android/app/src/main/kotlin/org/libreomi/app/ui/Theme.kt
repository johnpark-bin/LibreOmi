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
 * 색은 Catppuccin Latte(라이트) / Mocha(다크)와 Mauve 보라 강조다. 대비(AA 4.5:1)는 ThemeTest가 확인한다.
 */
val LightColors = lightColorScheme(
    primary = Color(0xFF7227D6),
    onPrimary = Color.White,
    primaryContainer = Color(0xFFE8DCF9),
    onPrimaryContainer = Color(0xFF5C1CB8),
    inversePrimary = Color(0xFFCBA6F7),
    secondary = Color(0xFF5C5F77),
    onSecondary = Color.White,
    secondaryContainer = Color(0xFFE4DDF4),
    onSecondaryContainer = Color(0xFF4C4F69),
    tertiary = Color(0xFF8B476E),
    onTertiary = Color.White,
    tertiaryContainer = Color(0xFFF7D9EF),
    onTertiaryContainer = Color(0xFF5E2B4B),
    error = Color(0xFFB80D32),
    onError = Color.White,
    errorContainer = Color(0xFFF9D5DD),
    onErrorContainer = Color(0xFF880925),
    background = Color(0xFFEFF1F5),
    onBackground = Color(0xFF4C4F69),
    surface = Color(0xFFEFF1F5),
    onSurface = Color(0xFF4C4F69),
    surfaceVariant = Color(0xFFCCD0DA),
    onSurfaceVariant = Color(0xFF5C5F77),
    surfaceTint = Color(0xFF7227D6),
    inverseSurface = Color(0xFF313244),
    inverseOnSurface = Color(0xFFEFF1F5),
    outline = Color(0xFF8C8FA1),
    outlineVariant = Color(0xFFBCC0CC),
    surfaceBright = Color(0xFFFFFFFF),
    surfaceDim = Color(0xFFDCE0E8),
    surfaceContainerLowest = Color.White,
    surfaceContainerLow = Color(0xFFE6E9EF),
    surfaceContainer = Color(0xFFE6E9EF),
    surfaceContainerHigh = Color(0xFFDCE0E8),
    surfaceContainerHighest = Color(0xFFCCD0DA),
)

val DarkColors = darkColorScheme(
    primary = Color(0xFFCBA6F7),
    onPrimary = Color(0xFF11111B),
    primaryContainer = Color(0xFF3D2C59),
    onPrimaryContainer = Color(0xFFEFE2FE),
    inversePrimary = Color(0xFF7227D6),
    secondary = Color(0xFFBAC2DE),
    onSecondary = Color(0xFF181825),
    secondaryContainer = Color(0xFF45475A),
    onSecondaryContainer = Color(0xFFCDD6F4),
    tertiary = Color(0xFFF5C2E7),
    onTertiary = Color(0xFF11111B),
    tertiaryContainer = Color(0xFF52354C),
    onTertiaryContainer = Color(0xFFFBE2F4),
    error = Color(0xFFF38BA8),
    onError = Color(0xFF11111B),
    errorContainer = Color(0xFF562535),
    onErrorContainer = Color(0xFFF9CBD7),
    background = Color(0xFF1E1E2E),
    onBackground = Color(0xFFCDD6F4),
    surface = Color(0xFF1E1E2E),
    onSurface = Color(0xFFCDD6F4),
    surfaceVariant = Color(0xFF45475A),
    onSurfaceVariant = Color(0xFFBAC2DE),
    surfaceTint = Color(0xFFCBA6F7),
    inverseSurface = Color(0xFFEFF1F5),
    inverseOnSurface = Color(0xFF1E1E2E),
    outline = Color(0xFF7F849C),
    outlineVariant = Color(0xFF45475A),
    surfaceBright = Color(0xFF45475A),
    surfaceDim = Color(0xFF11111B),
    surfaceContainerLowest = Color(0xFF11111B),
    surfaceContainerLow = Color(0xFF181825),
    surfaceContainer = Color(0xFF252636),
    surfaceContainerHigh = Color(0xFF313244),
    surfaceContainerHighest = Color(0xFF45475A),
)

private val ColorScheme.isLight get() = surface.luminance() > 0.5f

/** Material에 없는 상태 색(Catppuccin Latte AA / Mocha). 늘 문구나 아이콘과 함께 쓴다. */
val ColorScheme.ok get() = if (isLight) Color(0xFF266B1A) else Color(0xFFA6E3A1)
val ColorScheme.warn get() = if (isLight) Color(0xFF805000) else Color(0xFFF9E2AF)
val ColorScheme.warnContainer get() = if (isLight) Color(0xFFF7E4C2) else Color(0xFF4D3E24)
val ColorScheme.onWarnContainer get() = if (isLight) Color(0xFF523300) else Color(0xFFF9E2AF)

/** 기록 검색 매칭 강조 토큰(Catppuccin Latte AA / Mocha). */
val ColorScheme.searchHighlight get() = warnContainer
val ColorScheme.onSearchHighlight get() = onWarnContainer
val ColorScheme.searchActiveHighlight get() = primary
val ColorScheme.onSearchActiveHighlight get() = onPrimary

/** 월간 캘린더 고정 6주 격자의 전경(현재 달)·후경(인접 월)·저채도 배지 불투명 토큰(`docs/11-ui-guide.md`). */
val ColorScheme.calendarGridContainer get() = if (isLight) Color(0xFFDCE0E8) else Color(0xFF181825)
val ColorScheme.calendarInMonth get() = if (isLight) Color.White else Color(0xFF252636)
val ColorScheme.calendarOutOfMonth get() = background
val ColorScheme.calendarBadgeMuted get() = surfaceContainerHigh
val ColorScheme.onCalendarBadgeMuted get() = onSurfaceVariant
val ColorScheme.todayRing get() = if (isLight) Color(0xFFB46B00) else Color(0xFFF9E2AF)
val ColorScheme.onOk get() = if (isLight) Color.White else Color(0xFF11111B)

/** 녹음 중 표시와 멈춤 버튼에만 쓴다(Catppuccin Latte Red). */
val ColorScheme.recording get() = Color(0xFFD20F39)
val ColorScheme.onRecording get() = Color.White

/** 화자 배지(Catppuccin Mocha 파스텔). 다섯 색을 돌려 쓰고 글자는 늘 [OnSpeaker](Crust)다. */
val SpeakerColors = listOf(
    Color(0xFFCBA6F7),
    Color(0xFFA6E3A1),
    Color(0xFFF9E2AF),
    Color(0xFF89DCEB),
    Color(0xFFF5C2E7),
)
val OnSpeaker = Color(0xFF11111B)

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
    /** Live 대기 화면 단일 시선 캔버스 최대 폭. */
    val liveContent = 680.dp
    /** Live 녹음 중 2열의 좌측 제어 레일 폭. */
    val liveRail = 320.dp
    val liveRailCompact = 300.dp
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
