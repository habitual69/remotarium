package io.github.remotarium

import android.app.Application
import android.content.Context
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.rt_mobile.Engine
import uniffi.rt_mobile.Fault
import uniffi.rt_mobile.Folders
import java.io.File

sealed interface Start {
    data object Waiting : Start
    data class Ready(val engine: Engine) : Start
    data class Failed(val why: String) : Start
}

/** Holds the engine. rclone ends by itself when Android ends this process. */
class App : Application() {
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    val start = MutableStateFlow<Start>(Start.Waiting)

    override fun onCreate() {
        super.onCreate()
        begin()
    }

    fun begin() {
        start.value = Start.Waiting
        scope.launch {
            start.value = try {
                Start.Ready(withContext(Dispatchers.IO) { launchEngine() })
            } catch (e: Exception) {
                Start.Failed(e.words())
            }
        }
    }

    private suspend fun launchEngine(): Engine {
        val rclone = File(applicationInfo.nativeLibraryDir, "librclone.so")
        val engine = Engine.start(Folders(rclone.path, filesDir.path, cacheDir.path))
        engine.ready()
        return engine
    }

    /**
     * Waits until rclone runs. Call the engine from `Dispatchers.Main`, `Default`, `IO` or `runBlocking`, never
     * from `Unconfined`: that goes on in the engine's own thread, and a second call from there ends the app.
     */
    suspend fun engine(): Engine {
        val now = start.first { it !is Start.Waiting }
        if (now is Start.Failed) throw Fault.Failed(now.why)
        return (now as Start.Ready).engine
    }
}

val Context.app get() = applicationContext as App

/** What went wrong, for people. */
fun Throwable.words(): String = when (this) {
    is Fault.Failed -> text
    else -> message ?: "Something went wrong."
}
