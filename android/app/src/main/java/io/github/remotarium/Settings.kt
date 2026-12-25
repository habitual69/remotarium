package io.github.remotarium

import android.content.ComponentName
import android.content.Context
import android.content.pm.PackageManager
import android.provider.DocumentsContract
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp

private fun Context.clouds() = ComponentName(this, CloudProvider::class.java)

private fun Context.sharesClouds() =
    packageManager.getComponentEnabledSetting(clouds()) == PackageManager.COMPONENT_ENABLED_STATE_ENABLED

private fun Context.shareClouds(on: Boolean) {
    val state = if (on) PackageManager.COMPONENT_ENABLED_STATE_ENABLED else PackageManager.COMPONENT_ENABLED_STATE_DISABLED
    packageManager.setComponentEnabledSetting(clouds(), state, PackageManager.DONT_KILL_APP)
    contentResolver.notifyChange(DocumentsContract.buildRootsUri("$packageName.clouds"), null)
}

@Composable
fun SettingsScreen() {
    val context = LocalContext.current
    var shared by remember { mutableStateOf(context.sharesClouds()) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { runCatching { focus.requestFocus() } }
    Column(Modifier.verticalScroll(rememberScrollState()).padding(horizontal = 16.dp), Arrangement.spacedBy(8.dp)) {
        Text("Settings", Modifier.padding(start = 14.dp, top = 24.dp, bottom = 4.dp), MaterialTheme.colorScheme.onBackground, style = MaterialTheme.typography.titleLarge)
        Line(
            "Show my clouds in Android's file picker", Modifier.focusRequester(focus),
            below = "Other apps can then open a file that you pick. They can't change anything.",
            end = if (shared) "On" else "Off",
        ) {
            context.shareClouds(!shared)
            shared = !shared
        }
        Text(
            "Remotarium ${BuildConfig.VERSION_NAME}, with rclone. Fonts: IBM Plex Sans and Phosphor Icons.",
            Modifier.padding(14.dp), MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodySmall,
        )
    }
}
