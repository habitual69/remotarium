package io.github.remotarium

import android.content.Context
import android.content.Intent
import android.text.format.Formatter
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleResumeEffect
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import uniffi.rt_mobile.Engine
import uniffi.rt_mobile.Entry
import uniffi.rt_mobile.Kind
import java.text.DateFormat
import java.util.Date

private val Kind.glyph
    get() = when (this) {
        Kind.FOLDER -> Glyphs.FOLDER
        Kind.VIDEO -> Glyphs.FILM
        Kind.AUDIO -> Glyphs.MUSIC
        Kind.PICTURE -> Glyphs.IMAGE
        Kind.SUBTITLES -> Glyphs.TEXT
        Kind.OTHER -> Glyphs.FILE
    }

fun Context.size(bytes: Long): String = Formatter.formatShortFileSize(this, bytes)

@Composable
fun BrowseScreen(
    engine: Engine,
    place: String,
    /** The item that one came from or used last, by folder. */
    memory: MutableMap<String, String>,
    onFolder: (String) -> Unit,
    onPhoto: (String) -> Unit,
) {
    val context = LocalContext.current
    var entries by remember(place) { mutableStateOf<List<Entry>?>(null) }
    var trouble by remember(place) { mutableStateOf<String?>(null) }
    var round by remember { mutableIntStateOf(0) }
    var focusRound by remember(place) { mutableIntStateOf(0) }
    var chosen by remember(place) { mutableStateOf<Entry?>(null) }
    val focus = remember { FocusRequester() }
    val list = remember(place) { LazyListState() }

    // Again after a film, which changes how far it was seen.
    LifecycleResumeEffect(place) {
        round++
        onPauseOrDispose { }
    }
    LaunchedEffect(place, round) {
        if (round == 0) return@LaunchedEffect
        try {
            entries = engine.list(place)
            trouble = null
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            trouble = e.words()
            entries = null
        }
        focusRound++
    }

    val all = entries
    val target = all?.indexOfFirst { it.place == memory[place] }?.coerceAtLeast(0) ?: 0
    LaunchedEffect(place, focusRound) {
        if (focusRound == 0) return@LaunchedEffect
        if (!all.isNullOrEmpty()) list.scrollToItem((target - 3).coerceAtLeast(0))
        withFrameNanos { }
        runCatching { focus.requestFocus() }
    }

    Column(Modifier.fillMaxSize().padding(horizontal = 16.dp)) {
        Text(
            context.title(engine, place), Modifier.padding(start = 14.dp, top = 24.dp, bottom = 12.dp),
            MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis,
            style = MaterialTheme.typography.titleMedium,
        )
        when {
            trouble != null -> Notice(trouble!!, "Try again", focus = focus) { trouble = null; round++ }
            all == null -> Middle { CircularProgressIndicator() }
            all.isEmpty() -> Notice("This folder is empty.", "Look again", focus = focus) { entries = null; round++ }
            else -> LazyColumn(Modifier.fillMaxSize(), list, verticalArrangement = Arrangement.spacedBy(2.dp)) {
                itemsIndexed(all, { _, e -> e.place }) { i, e ->
                    val seen = if (e.length > 0 && e.seen > 0) e.seen.toFloat() / e.length else null
                    Line(
                        e.name,
                        if (i == target) Modifier.focusRequester(focus) else Modifier,
                        e.kind.glyph,
                        end = if (e.size >= 0) context.size(e.size) else null,
                        progress = seen,
                        onMenu = { memory[place] = e.place; chosen = e },
                    ) {
                        memory[place] = e.place
                        when (e.kind) {
                            Kind.FOLDER -> onFolder(e.place)
                            Kind.VIDEO, Kind.AUDIO -> context.play(e.place)
                            Kind.PICTURE -> onPhoto(e.place)
                            else -> chosen = e
                        }
                    }
                }
            }
        }
    }
    chosen?.let { e ->
        Actions(engine, e, { chosen = null }) { name ->
            chosen = null
            val next = if (name != null) {
                e.place.removeSuffix(e.name) + name
            } else {
                val i = all.orEmpty().indexOf(e)
                (all?.getOrNull(i + 1) ?: all?.getOrNull(i - 1))?.place
            }
            next?.let { memory[place] = it }
            round++
        }
    }
}

/** Such as `films › 2026`. */
private fun Context.title(engine: Engine, place: String): String {
    val here = engine.downloadsPlace()
    val text = if (place.startsWith(here)) "Downloads" + place.removePrefix(here) else place.replaceFirst(":", "/")
    val parts = text.trim('/').split('/')
    // The end of a long path says more than its beginning.
    return (if (parts.size > 3) listOf(parts[0], "…") + parts.takeLast(2) else parts).joinToString("  ›  ")
}

fun Context.play(place: String) =
    startActivity(Intent(this, PlayerActivity::class.java).putExtra(PlayerActivity.PLACE, place))

private enum class Step { MENU, RENAME, DELETE, DETAILS }

/** What can be done with a file or folder. [onDone] gets its new name, or nothing if it is gone. */
@Composable
private fun Actions(engine: Engine, e: Entry, onClose: () -> Unit, onDone: (name: String?) -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var step by remember { mutableStateOf(Step.MENU) }
    var busy by remember { mutableStateOf(false) }
    var failed by remember { mutableStateOf<String?>(null) }
    val folder = e.kind == Kind.FOLDER
    val here = e.place.startsWith(engine.downloadsPlace())
    fun run(name: String?, work: suspend () -> Unit) {
        if (busy) return
        busy = true
        scope.launch {
            try {
                work()
                onDone(name)
            } catch (x: CancellationException) {
                throw x
            } catch (x: Exception) {
                failed = x.words()
            }
            busy = false
        }
    }
    failed?.let {
        Ask("This did not work", it, listOf(Choice("Close", act = onClose)), onClose)
        return
    }
    when (step) {
        Step.MENU -> Ask(e.name, null, buildList {
            if (e.kind == Kind.VIDEO || e.kind == Kind.AUDIO) {
                add(Choice(if (e.seen > 0) "Go on playing" else "Play") { onClose(); context.play(e.place) })
                if (e.seen > 0) add(Choice("Play from the beginning") {
                    engine.remember(e.place, 0, 0)
                    onClose()
                    context.play(e.place)
                })
            }
            if (!folder) add(Choice("Open with…") {
                context.openWith(e)?.let { failed = it } ?: onClose()
            })
            if (!here) add(Choice("Download") {
                try {
                    engine.download(e.place, folder)
                    DownloadService.start(context)
                    onClose()
                } catch (x: Exception) {
                    failed = x.words()
                }
            })
            add(Choice("Rename") { step = Step.RENAME })
            add(Choice("Details") { step = Step.DETAILS })
            add(Choice("Delete", danger = true) { step = Step.DELETE })
        }, onClose)

        Step.RENAME -> {
            // The ending is rarely what one wants to change.
            val end = if (folder) e.name.length else e.name.lastIndexOf('.').takeIf { it > 0 } ?: e.name.length
            var name by remember { mutableStateOf(e.name) }
            Ask("Rename", null, listOf(
                Choice("Rename", enabled = !busy && name.isNotBlank()) { run(name) { engine.rename(e.place, folder, name) } },
                Choice("Cancel", act = onClose),
            ), onClose) {
                Field(e.name, end) { name = it }
            }
        }

        Step.DETAILS -> {
            val amount = amount(engine, e)
            val time = e.modified?.let { DateFormat.getDateTimeInstance().format(Date(it)) }
            Ask(e.name, listOfNotNull(e.place, amount.first, time?.let { "Changed $it" }).joinToString("\n"), listOf(Choice("Close", act = onClose)), onClose)
        }

        Step.DELETE -> {
            val (text, counted) = amount(engine, e)
            val what = if (folder) "Everything in this folder is deleted: $text" else text
            Ask("Delete ${e.name}?", "$what\n\nSome services keep deleted files in a trash folder. Others delete them for good.", listOf(
                Choice("Cancel", act = onClose),
                Choice(if (busy) "Deleting…" else "Delete", danger = true, enabled = counted && !busy) { run(null) { engine.delete(e.place, folder) } },
            ), onClose)
        }
    }
}

/** How much this is, and whether that is known, or known to be unknown. */
@Composable
private fun amount(engine: Engine, e: Entry): Pair<String, Boolean> {
    val context = LocalContext.current
    if (e.kind != Kind.FOLDER) {
        return (if (e.size >= 0) context.size(e.size) else "Unknown size") to true
    }
    var text by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(Unit) {
        text = try {
            val a = engine.measure(e.place)
            "${a.count} ${if (a.count == 1L) "file" else "files"}, ${context.size(a.bytes)}"
        } catch (x: CancellationException) {
            throw x
        } catch (x: Exception) {
            "the files could not be counted"
        }
    }
    return (text ?: "counting…") to (text != null)
}
