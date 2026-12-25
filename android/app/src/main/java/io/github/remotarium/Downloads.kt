package io.github.remotarium

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import uniffi.rt_mobile.Download
import uniffi.rt_mobile.Engine
import uniffi.rt_mobile.Progress

private val Download.active get() = state == Progress.WAITING || state == Progress.RUNNING
private val Download.part get() = if (total > 0) bytes.toFloat() / total else 0f

@Composable
fun DownloadsScreen(engine: Engine, onFolder: (String) -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var all by remember { mutableStateOf(engine.downloads()) }
    var stopping by remember { mutableStateOf<Download?>(null) }
    var failed by remember { mutableStateOf<String?>(null) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) {
        runCatching { focus.requestFocus() }
        while (true) {
            all = engine.downloads()
            delay(700)
        }
    }
    if (all.any { it.active }) AskForNotifications()
    LazyColumn(Modifier.fillMaxSize().padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
        item {
            Text("Downloads", Modifier.padding(start = 14.dp, top = 24.dp, bottom = 12.dp), MaterialTheme.colorScheme.onBackground, style = MaterialTheme.typography.titleLarge)
        }
        item {
            Line("Files on this device", Modifier.focusRequester(focus), Glyphs.FOLDER) { onFolder(engine.downloadsPlace()) }
        }
        if (all.any { !it.active }) {
            item {
                Line("Clear this list", below = "The files stay") {
                    try {
                        engine.clearDownloads()
                    } catch (e: Exception) {
                        failed = e.words()
                    }
                    all = engine.downloads()
                }
            }
        }
        items(all, { it.id }) { d ->
            val text = when (d.state) {
                Progress.WAITING -> "Waiting"
                Progress.RUNNING -> "${context.size(d.bytes)} of ${context.size(d.total)}"
                Progress.DONE -> "Finished"
                Progress.STOPPED -> "Stopped. Choose it to go on"
                Progress.FAILED -> "${d.error ?: "It did not work."} Choose it to try again"
            }
            Line(
                d.name, icon = Glyphs.DOWNLOAD, below = text, danger = d.state == Progress.FAILED,
                progress = if (d.state == Progress.RUNNING) d.part else null,
            ) {
                when {
                    d.active -> stopping = d
                    d.state == Progress.DONE -> onFolder(engine.downloadsPlace())
                    else -> scope.launch {
                        try {
                            engine.retryDownload(d.id)
                            DownloadService.start(context)
                        } catch (e: Exception) {
                            failed = e.words()
                        }
                    }
                }
            }
        }
    }
    stopping?.let { d ->
        Ask("Stop downloading ${d.name}?", null, listOf(
            Choice("Go on") { stopping = null },
            Choice("Stop", danger = true) { engine.stopDownload(d.id); stopping = null },
        ), { stopping = null })
    }
    failed?.let { Ask("This did not work", it, listOf(Choice("Close") { failed = null }), { failed = null }) }
}

/** Keeps the app alive while something is downloaded, and shows how far it is. */
class DownloadService : Service() {
    companion object {
        private const val CHANNEL = "downloads"

        fun start(context: Context) =
            ContextCompat.startForegroundService(context, Intent(context, DownloadService::class.java))
    }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private var watching = false

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val manager = getSystemService(NotificationManager::class.java)
        if (Build.VERSION.SDK_INT >= 26) {
            manager.createNotificationChannel(NotificationChannel(CHANNEL, "Downloads", NotificationManager.IMPORTANCE_LOW))
        }
        val kind = if (Build.VERSION.SDK_INT >= 29) ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC else 0
        ServiceCompat.startForeground(this, 1, notification("Starting…", 0f), kind)
        if (!watching) {
            watching = true
            scope.launch {
                val engine = try {
                    app.engine()
                } catch (e: Exception) {
                    return@launch stopSelf()
                }
                while (true) {
                    val active = engine.downloads().filter { it.active }
                    if (active.isEmpty()) break
                    val now = active.firstOrNull { it.state == Progress.RUNNING } ?: active.last()
                    val more = if (active.size > 1) " and ${active.size - 1} more" else ""
                    manager.notify(1, notification(now.name + more, now.part))
                    delay(1000)
                }
                stopSelf()
            }
        }
        return START_NOT_STICKY
    }

    private fun notification(text: String, part: Float): Notification {
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        return NotificationCompat.Builder(this, CHANNEL)
            .setSmallIcon(android.R.drawable.stat_sys_download)
            .setContentTitle("Downloading")
            .setContentText(text)
            .setProgress(100, (part * 100).toInt(), part == 0f)
            .setContentIntent(open)
            .setOngoing(true)
            .build()
    }

    /** Android allows six hours a day. What is left can be continued from the list. */
    override fun onTimeout(startId: Int, fgsType: Int) = stopSelf()

    override fun onDestroy() {
        scope.cancel()
        super.onDestroy()
    }
}

/** Asks once whether progress may be shown while the app is not open. */
@Composable
fun AskForNotifications() {
    if (Build.VERSION.SDK_INT < 33) return
    val context = LocalContext.current
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { }
    LaunchedEffect(Unit) {
        val had = ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS)
        if (had != PackageManager.PERMISSION_GRANTED && !context.isTv()) ask.launch(Manifest.permission.POST_NOTIFICATIONS)
    }
}
