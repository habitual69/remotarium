package io.github.remotarium

import android.content.ComponentName
import android.content.Context
import android.content.pm.PackageManager
import android.provider.DocumentsContract
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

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
    var licences by remember { mutableStateOf(false) }
    /** Whether one comes back from there. */
    var read by remember { mutableStateOf(false) }
    if (licences) {
        Licences { licences = false; read = true }
        return
    }
    LaunchedEffect(Unit) { runCatching { focus.requestFocus() } }
    Column(Modifier.verticalScroll(rememberScrollState()).padding(horizontal = 16.dp), Arrangement.spacedBy(8.dp)) {
        Text("Settings", Modifier.padding(start = 14.dp, top = 24.dp, bottom = 4.dp), MaterialTheme.colorScheme.onBackground, style = MaterialTheme.typography.titleLarge)
        Line(
            "Show my clouds in Android's file picker", if (read) Modifier else Modifier.focusRequester(focus),
            below = "Other apps can then open a file that you pick. They can't change anything.",
            end = if (shared) "On" else "Off",
        ) {
            context.shareClouds(!shared)
            shared = !shared
        }
        Line("Licences", if (read) Modifier.focusRequester(focus) else Modifier, below = "Of rclone and everything else in this app") { licences = true }
        Text(
            "Remotarium ${BuildConfig.VERSION_NAME}, with rclone. It is not affiliated with the rclone project.",
            Modifier.padding(14.dp), MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodySmall,
        )
    }
}

/** A long text. Up and down move it, because there is nothing in it to choose. */
@Composable
private fun Licences(onClose: () -> Unit) {
    val context = LocalContext.current
    val focus = remember { FocusRequester() }
    val list = rememberLazyListState()
    val scope = rememberCoroutineScope()
    val lines by produceState(emptyList<String>()) {
        value = withContext(Dispatchers.IO) {
            runCatching { context.assets.open("licences.txt").bufferedReader().use { it.readLines() } }
                .getOrDefault(listOf("The licences are missing in this build."))
        }
    }
    BackHandler(onBack = onClose)
    LaunchedEffect(Unit) { runCatching { focus.requestFocus() } }
    LazyColumn(
        Modifier.fillMaxSize().padding(horizontal = 30.dp).focusRequester(focus).onKeyEvent { e ->
            val by = when (e.key) {
                Key.DirectionDown -> 400f
                Key.DirectionUp -> -400f
                else -> return@onKeyEvent false
            }
            if (e.type == KeyEventType.KeyDown) scope.launch { list.scrollBy(by) }
            true
        }.focusable(),
        list,
    ) {
        items(lines) { Text(it, color = MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodySmall) }
    }
}
