package io.github.remotarium

import android.content.Intent
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.rt_mobile.Engine
import uniffi.rt_mobile.Fault
import uniffi.rt_mobile.Parcel
import java.io.File

private val anyFile = Intent(Intent.ACTION_OPEN_DOCUMENT).setType("*/*").addCategory(Intent.CATEGORY_OPENABLE)

/** Waits for remotes from the desktop app, or reads an `rclone.conf`. */
@Composable
fun AddScreen(
    engine: Engine,
    canPick: Boolean = LocalContext.current.handles(anyFile),
    onAdded: (List<String>) -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var round by remember { mutableIntStateOf(0) }
    var code by remember { mutableStateOf<String?>(null) }
    var address by remember { mutableStateOf<String?>(null) }
    var trouble by remember { mutableStateOf<String?>(null) }
    var parcel by remember { mutableStateOf<Parcel?>(null) }
    var failed by remember { mutableStateOf<String?>(null) }
    /** A chosen file that has a password, whether the last try was wrong, and how many there were. */
    var locked by remember { mutableStateOf<Triple<File, Boolean, Int>?>(null) }
    val focus = remember { FocusRequester() }

    // The door is open only while this screen is.
    val life = LocalLifecycleOwner.current
    LaunchedEffect(round) {
        life.repeatOnLifecycle(Lifecycle.State.STARTED) {
            // There is a question to answer first.
            if (parcel != null) return@repeatOnLifecycle
            trouble = null
            try {
                engine.receiver().use { box ->
                    code = box.code()
                    address = box.address()
                    parcel = box.receive()
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                trouble = e.words()
            }
            code = null
        }
    }
    LaunchedEffect(Unit) { runCatching { focus.requestFocus() } }

    fun open(file: File, password: String?) = scope.launch {
        try {
            parcel = engine.openConfig(file.path, password)
            locked = null
            file.delete()
        } catch (e: Fault.Locked) {
            locked = Triple(file, e.wrong, (locked?.third ?: 0) + 1)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            locked = null
            file.delete()
            failed = e.words()
        }
    }
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri: Uri? ->
        if (uri != null) scope.launch {
            val file = File(context.cacheDir, "incoming.conf")
            try {
                withContext(Dispatchers.IO) {
                    context.contentResolver.openInputStream(uri)!!.use { from ->
                        file.outputStream().use { from.copyTo(it) }
                    }
                }
                open(file, null)
            } catch (e: Exception) {
                failed = "The file can't be read. ${e.words()}"
            }
        }
    }
    fun accept(p: Parcel, replace: Boolean) {
        parcel = null
        scope.launch {
            try {
                engine.accept(p, replace)
                onAdded(p.names())
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                failed = e.words()
                round++
            }
        }
    }

    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 30.dp, vertical = 24.dp).widthIn(max = 560.dp),
        Arrangement.spacedBy(12.dp),
    ) {
        val colors = MaterialTheme.colorScheme
        val words = MaterialTheme.typography
        Text("Add remotes", style = words.headlineMedium, color = colors.onBackground)
        Text(
            "On your computer, open Remotarium and choose Remotes, then “Send to another device…”. Type this there:",
            style = words.bodyLarge, color = colors.onSurfaceVariant,
        )
        if (code != null) {
            Text("Address", style = words.bodyMedium, color = colors.onSurfaceVariant)
            Text(address ?: "This device is not in a network.", style = words.headlineMedium, color = colors.primary)
            Text("Code", style = words.bodyMedium, color = colors.onSurfaceVariant)
            Text(code!!, fontFamily = FontFamily.Monospace, fontSize = 30.sp, color = colors.primary)
        }
        if (trouble != null) Text(trouble!!, style = words.bodyLarge, color = colors.error)
        Line("New code", Modifier.focusRequester(focus), selected = true) { round++ }
        if (canPick) {
            Line("Open an rclone.conf file…", selected = true) { pick.launch(arrayOf("*/*")) }
        }
    }

    parcel?.let { p ->
        val taken = remember(p) { p.taken() }
        val names = remember(p) { p.names() }
        val useless = remember(p) { p.useless() }
        val note = if (useless.isEmpty()) "" else "\n\nLeft out, because they lead to folders of the computer: ${useless.joinToString()}"
        when {
            names.isEmpty() -> Ask("Nothing to add", "All of these remotes lead to folders of the computer.", listOf(Choice("Close") { parcel = null; round++ }), { parcel = null; round++ })
            taken.isEmpty() && useless.isEmpty() -> LaunchedEffect(p) { accept(p, false) }
            taken.isEmpty() -> Ask("Add ${names.joinToString()}?", note.trim(), listOf(
                Choice("Add") { accept(p, false) },
                Choice("Cancel") { parcel = null; round++ },
            ), { parcel = null; round++ })
            else -> Ask("Replace what is here?", "These are on this device already: ${taken.joinToString()}$note", listOf(
                Choice("Keep mine, add the others") { accept(p, false) },
                Choice("Replace", danger = true) { accept(p, true) },
                Choice("Cancel") { parcel = null; round++ },
            ), { parcel = null; round++ })
        }
    }
    // Each try starts with an empty field.
    locked?.let { (file, wrong, tries) ->
        key(tries) {
            var password by remember { mutableStateOf("") }
            fun close() { file.delete(); locked = null }
            Ask("This file has a password", if (wrong) "That password is not right." else null, listOf(
                Choice("Open", enabled = password.isNotEmpty()) { open(file, password) },
                Choice("Cancel") { close() },
            ), ::close) {
                Field("", secret = true) { password = it }
            }
        }
    }
    failed?.let { Ask("The remotes were not added", it, listOf(Choice("Close") { failed = null }), { failed = null }) }
}
