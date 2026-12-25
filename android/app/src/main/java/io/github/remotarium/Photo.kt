package io.github.remotarium

import androidx.compose.foundation.background
import androidx.compose.foundation.focusable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.material3.CircularProgressIndicator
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.layout.ContentScale
import coil.compose.SubcomposeAsyncImage
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import uniffi.rt_mobile.Engine
import uniffi.rt_mobile.Entry
import uniffi.rt_mobile.Kind

/** One photo on the whole screen. Left and right, or a swipe, show the next one. */
@Composable
fun PhotoScreen(engine: Engine, place: String, onShown: (String) -> Unit) {
    var photos by remember { mutableStateOf<List<Entry>?>(null) }
    var trouble by remember { mutableStateOf<String?>(null) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(place) {
        try {
            photos = engine.list(parent(place)).filter { it.kind == Kind.PICTURE }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            trouble = e.words()
        }
    }
    Box(Modifier.fillMaxSize().background(Color.Black)) {
        val all = photos
        when {
            trouble != null || all?.isEmpty() == true -> Middle { Text(trouble ?: "This photo is no longer there.", color = Color.White) }
            all == null -> Middle { CircularProgressIndicator() }
            else -> {
                val first = all.indexOfFirst { it.place == place }.coerceAtLeast(0)
                val pager = rememberPagerState(first) { all.size }
                val scope = rememberCoroutineScope()
                LaunchedEffect(pager.currentPage) { onShown(all[pager.currentPage].place) }
                LaunchedEffect(Unit) { runCatching { focus.requestFocus() } }
                HorizontalPager(
                    pager,
                    Modifier.fillMaxSize().focusRequester(focus).onKeyEvent { e ->
                        val by = when (e.key) {
                            Key.DirectionRight -> 1
                            Key.DirectionLeft -> -1
                            else -> return@onKeyEvent false
                        }
                        if (e.type == KeyEventType.KeyDown) {
                            // Without waiting for the animation, so that quick presses all count.
                            val to = (pager.targetPage + by).coerceIn(all.indices)
                            scope.launch { pager.animateScrollToPage(to) }
                        }
                        true
                    }.focusable(),
                ) { page -> Photo(engine, all[page]) }
            }
        }
    }
}

@Composable
private fun Photo(engine: Engine, photo: Entry) {
    var url by remember { mutableStateOf<String?>(null) }
    var trouble by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(photo.place) {
        try {
            url = engine.stream(photo.place)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            trouble = e.words()
        }
    }
    when {
        trouble != null -> Middle { Text(trouble!!, color = Color.White) }
        url == null -> Middle { CircularProgressIndicator() }
        else -> SubcomposeAsyncImage(
            url, photo.name, Modifier.fillMaxSize(), contentScale = ContentScale.Fit,
            loading = { Middle { CircularProgressIndicator() } },
            error = { Middle { Text("${photo.name} can't be shown.", color = Color.White) } },
        )
    }
}
