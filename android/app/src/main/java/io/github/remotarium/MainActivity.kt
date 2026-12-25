package io.github.remotarium

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import uniffi.rt_mobile.Engine
import uniffi.rt_mobile.Remote

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            AppTheme {
                val start by app.start.collectAsState()
                Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background).safeDrawingPadding()) {
                    when (val s = start) {
                        Start.Waiting -> Middle { CircularProgressIndicator() }
                        is Start.Failed -> Middle {
                            val focus = remember { FocusRequester() }
                            Notice("Remotarium could not start. ${s.why}", "Try again", focus = focus) { app.begin() }
                            LaunchedEffect(Unit) { runCatching { focus.requestFocus() } }
                        }
                        is Start.Ready -> Home(s.engine)
                    }
                }
            }
        }
    }
}

@Composable
fun Middle(content: @Composable () -> Unit) = Box(Modifier.fillMaxSize(), Alignment.Center) { content() }

object Glyphs {
    const val FOLDER = "\uE25A"
    const val FILM = "\uE792"
    const val MUSIC = "\uE33C"
    const val IMAGE = "\uE2CA"
    const val TEXT = "\uE1A8"
    const val FILE = "\uE230"
    const val CLOUD = "\uE1AA"
    const val DOWNLOAD = "\uE20C"
    const val PLUS = "\uE3D4"
    const val GEAR = "\uE272"
}

/** Screens that are not a folder. No place looks like this. */
private const val ADD = "\u0001add"
private const val DOWNLOADS = "\u0001downloads"
private const val SETTINGS = "\u0001settings"
private const val PHOTO = "\u0001photo:"

/** The list of clouds, with the open screen beside it or, on a phone, over it. */
@Composable
private fun Home(engine: Engine) {
    // Kept as one text, so that Android can bring it back after it ended the app.
    var saved by rememberSaveable { mutableStateOf("") }
    val stack = if (saved.isEmpty()) emptyList() else saved.split('\u0000')
    fun go(to: List<String>) { saved = to.joinToString("\u0000") }

    var remotes by remember { mutableStateOf<List<Remote>?>(null) }
    var trouble by remember { mutableStateOf<String?>(null) }
    var round by remember { mutableIntStateOf(0) }
    LaunchedEffect(round) {
        try {
            remotes = engine.remotes()
            trouble = null
        } catch (e: Exception) {
            trouble = e.words()
        }
    }
    val memory = remember { mutableMapOf<String, String>() }
    BackHandler(stack.isNotEmpty()) { go(stack.dropLast(1)) }

    val top = stack.lastOrNull()
    if (top != null && top.startsWith(PHOTO)) {
        PhotoScreen(engine, top.removePrefix(PHOTO)) { memory[parent(it)] = it }
        return
    }
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val wide = maxWidth >= 640.dp
        Row(Modifier.fillMaxSize()) {
            if (wide || top == null) {
                Rail(
                    engine, remotes, trouble, stack.firstOrNull(),
                    // Something else has the focus while a screen is open.
                    wantsFocus = top == null,
                    if (wide) Modifier.width(250.dp).fillMaxHeight().background(MaterialTheme.colorScheme.surface) else Modifier.fillMaxSize(),
                    onChange = { round++ },
                ) { go(listOf(it)) }
            }
            if (wide || top != null) {
                Box(Modifier.weight(1f).focusGroup()) {
                    when (top) {
                        null -> Welcome(remotes)
                        ADD -> AddScreen(engine) { names ->
                            round++
                            memory.clear()
                            go(names.firstOrNull()?.let { listOf("$it:") } ?: emptyList())
                        }
                        DOWNLOADS -> DownloadsScreen(engine) { go(stack + it) }
                        SETTINGS -> SettingsScreen()
                        else -> BrowseScreen(
                            engine, top, memory,
                            onFolder = { go(stack + it) },
                            onPhoto = { go(stack + (PHOTO + it)) },
                        )
                    }
                }
            }
        }
    }
}

/** The folder of a place, in the form that the engine writes. */
fun parent(place: String) = when (val i = place.lastIndexOf('/')) {
    -1 -> place.substringBefore(':') + ":"
    0 -> "/"
    else -> place.substring(0, i)
}

@Composable
private fun Welcome(remotes: List<Remote>?) = Middle {
    val text = when {
        remotes == null -> ""
        remotes.isEmpty() -> "Choose “Add remotes” to bring the clouds from your computer here."
        else -> "Choose a cloud."
    }
    Text(text, Modifier.padding(32.dp), MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodyLarge)
}

@Composable
private fun Rail(
    engine: Engine,
    remotes: List<Remote>?,
    trouble: String?,
    open: String?,
    wantsFocus: Boolean,
    modifier: Modifier,
    onChange: () -> Unit,
    onOpen: (String) -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val focus = remember { FocusRequester() }
    var last by rememberSaveable { mutableStateOf<String?>(null) }
    var forget by remember { mutableStateOf<Remote?>(null) }
    var failed by remember { mutableStateOf<String?>(null) }
    val places = remotes.orEmpty().map { it.place }
    val fixed = listOf(DOWNLOADS, ADD, SETTINGS)
    val target = last.takeIf { it in places || it in fixed } ?: places.firstOrNull() ?: ADD
    LaunchedEffect(wantsFocus, remotes == null) {
        if (wantsFocus && remotes != null) runCatching { focus.requestFocus() }
    }
    fun mark(key: String) = if (key == target) Modifier.focusRequester(focus) else Modifier
    // Also one that was opened from elsewhere, such as after adding it.
    LaunchedEffect(open) { if (open != null) last = open }

    LazyColumn(modifier.padding(12.dp).focusGroup(), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        item {
            Text("Remotarium", Modifier.padding(start = 14.dp, top = 12.dp, bottom = 12.dp), MaterialTheme.colorScheme.onBackground, style = MaterialTheme.typography.titleLarge)
        }
        if (trouble != null) {
            item { Line(trouble, below = "Try again", danger = true, onClick = onChange) }
        }
        items(remotes.orEmpty(), { it.name }) { r ->
            Line(
                r.name, mark(r.place), Glyphs.CLOUD, selected = open == r.place,
                onMenu = { forget = r },
            ) { onOpen(r.place) }
        }
        item { Line("Downloads", mark(DOWNLOADS), Glyphs.DOWNLOAD, selected = open == DOWNLOADS) { onOpen(DOWNLOADS) } }
        item { Line("Add remotes", mark(ADD), Glyphs.PLUS, selected = open == ADD) { onOpen(ADD) } }
        item { Line("Settings", mark(SETTINGS), Glyphs.GEAR, selected = open == SETTINGS) { onOpen(SETTINGS) } }
    }

    forget?.let { r ->
        Ask(
            "Remove ${r.name} from this device?",
            "Its files are not touched. To get it back, send it from your computer again.",
            listOf(
                Choice("Cancel") { forget = null },
                Choice("Remove", danger = true) {
                    forget = null
                    scope.launch {
                        try {
                            engine.forgetRemote(r.name)
                            if (open == r.place) onOpen(DOWNLOADS)
                        } catch (e: Exception) {
                            failed = e.words()
                        }
                        onChange()
                    }
                },
            ),
            { forget = null },
        )
    }
    failed?.let { Ask("The remote was not removed", it, listOf(Choice("Close") { failed = null }), { failed = null }) }
}
