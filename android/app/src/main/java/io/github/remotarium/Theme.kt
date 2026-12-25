package io.github.remotarium

import android.app.UiModeManager
import android.content.Context
import android.content.res.Configuration
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.ExperimentalTextApi
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontVariation
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp

fun Context.isTv() =
    getSystemService(UiModeManager::class.java).currentModeType == Configuration.UI_MODE_TYPE_TELEVISION

/** The colors of the desktop app. */
private val Dark = darkColorScheme(
    background = Color(0xFF15181C), onBackground = Color(0xFFE6E9ED),
    surface = Color(0xFF1B1F24), onSurface = Color(0xFFE6E9ED),
    surfaceContainerHighest = Color(0xFF262C34), onSurfaceVariant = Color(0xFF9AA4B1),
    primary = Color(0xFF45BFAB), onPrimary = Color(0xFF06231F),
    primaryContainer = Color(0xFF1E3B39), onPrimaryContainer = Color(0xFFE6E9ED),
    outline = Color(0xFF2F363F), error = Color(0xFFF28579), onError = Color(0xFF2B0B08),
)
private val Light = lightColorScheme(
    background = Color(0xFFFFFFFF), onBackground = Color(0xFF1B2128),
    surface = Color(0xFFF3F5F7), onSurface = Color(0xFF1B2128),
    surfaceContainerHighest = Color(0xFFE6EAEE), onSurfaceVariant = Color(0xFF586470),
    primary = Color(0xFF0B7466), onPrimary = Color(0xFFFFFFFF),
    primaryContainer = Color(0xFFD8EEEA), onPrimaryContainer = Color(0xFF1B2128),
    outline = Color(0xFFD6DCE2), error = Color(0xFFB5362A), onError = Color(0xFFFFFFFF),
)

@OptIn(ExperimentalTextApi::class)
private fun plex(weight: Int) = Font(
    R.font.plex, FontWeight(weight),
    variationSettings = FontVariation.Settings(FontVariation.weight(weight)),
)
private val Plex = FontFamily(plex(400), plex(600))
val Icons = FontFamily(Font(R.font.phosphor))

private val Words = Typography(
    headlineMedium = TextStyle(fontFamily = Plex, fontWeight = FontWeight.SemiBold, fontSize = 24.sp),
    titleLarge = TextStyle(fontFamily = Plex, fontWeight = FontWeight.SemiBold, fontSize = 20.sp),
    titleMedium = TextStyle(fontFamily = Plex, fontWeight = FontWeight.SemiBold, fontSize = 16.sp),
    bodyLarge = TextStyle(fontFamily = Plex, fontSize = 16.sp, lineHeight = 23.sp),
    bodyMedium = TextStyle(fontFamily = Plex, fontSize = 14.sp, lineHeight = 20.sp),
    bodySmall = TextStyle(fontFamily = Plex, fontSize = 12.sp),
    labelLarge = TextStyle(fontFamily = Plex, fontWeight = FontWeight.SemiBold, fontSize = 14.sp),
)

@Composable
fun AppTheme(content: @Composable () -> Unit) {
    val dark = isSystemInDarkTheme() || LocalContext.current.isTv()
    MaterialTheme(if (dark) Dark else Light, typography = Words, content = content)
}
