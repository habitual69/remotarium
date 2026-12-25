package io.github.remotarium

import android.accessibilityservice.AccessibilityServiceInfo
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import android.os.Bundle
import android.system.Os
import android.system.OsConstants
import android.view.KeyEvent
import android.view.ViewGroup
import android.view.accessibility.AccessibilityNodeInfo
import android.view.accessibility.AccessibilityWindowInfo
import androidx.activity.compose.LocalActivityResultRegistryOwner
import androidx.activity.compose.setContent
import androidx.activity.result.ActivityResultRegistry
import androidx.activity.result.ActivityResultRegistryOwner
import androidx.activity.result.contract.ActivityResultContract
import androidx.compose.runtime.CompositionLocalProvider
import androidx.core.app.ActivityOptionsCompat
import androidx.lifecycle.Lifecycle
import androidx.media3.common.C
import androidx.media3.common.Format
import androidx.media3.common.TrackGroup
import androidx.media3.common.Tracks
import androidx.media3.common.util.UnstableApi
import androidx.media3.ui.PlayerView
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import uniffi.rt_mobile.Engine
import uniffi.rt_mobile.Entry
import uniffi.rt_mobile.Kind
import uniffi.rt_mobile.Progress
import java.io.File
import java.io.FileNotFoundException
import java.net.ServerSocket
import java.net.Socket

/** The whole app on a device, with a cloud that runs on the device itself. Uses only what a remote control has. */
@androidx.annotation.OptIn(UnstableApi::class)
@RunWith(AndroidJUnit4::class)
class AppTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val context: Context = instrumentation.targetContext
    private val cloud = File(context.cacheDir, "cloud")
    private lateinit var engine: Engine
    private lateinit var server: Process
    private val film = "Goa #1 100% é नाव.mp4"
    private val port = ServerSocket(0).use { it.localPort }

    private fun asset(name: String) = instrumentation.context.assets.open(name).use { it.readBytes() }

    private fun conf(text: String) = File(context.cacheDir, "test.conf").apply { writeText(text) }

    @Before
    fun setUp() = runBlocking<Unit> {
        // To see the keyboard as well.
        val ui = instrumentation.uiAutomation
        ui.serviceInfo = ui.serviceInfo.apply { flags = flags or AccessibilityServiceInfo.FLAG_RETRIEVE_INTERACTIVE_WINDOWS }
        cloud.deleteRecursively()
        File(cloud, "Films/Old").mkdirs()
        File(cloud, "Films/$film").writeBytes(asset("film.mp4"))
        File(cloud, "Films/Goa #1 100% é नाव.srt").writeText("1\n00:00:01,000 --> 00:00:59,000\nHello\n")
        File(cloud, "Films/Zoo.txt").writeText("zoo")
        serve()
        engine = context.app.engine()
        File(engine.downloadsPlace()).deleteRecursively()
        val box = engine.openConfig(conf("[box]\ntype = webdav\nurl = http://127.0.0.1:$port\nvendor = other\n").path, null)
        engine.accept(box, true)
        // From an earlier run.
        engine.remember("box:Films/$film", 0, 0)
    }

    private fun serve() {
        val rclone = File(context.applicationInfo.nativeLibraryDir, "librclone.so").path
        server = ProcessBuilder(rclone, "serve", "webdav", cloud.path, "--addr", "127.0.0.1:$port", "--dir-cache-time", "1s", "--config", "")
            .redirectErrorStream(true).redirectOutput(File(context.cacheDir, "cloud.log")).start()
        wait("the cloud") { runCatching { Socket("127.0.0.1", port).close() }.isSuccess }
    }

    @After
    fun tearDown() = runBlocking<Unit> {
        server.destroyForcibly().waitFor()
        for (r in engine.remotes()) if (r.name in listOf("box", "boxed")) engine.forgetRemote(r.name)
        engine.clearDownloads()
    }

    private fun wait(what: String, seconds: Int = 20, done: () -> Boolean) {
        val end = System.currentTimeMillis() + seconds * 1000
        while (!done()) {
            assertTrue("waited in vain for $what", System.currentTimeMillis() < end)
            Thread.sleep(100)
        }
    }

    private fun press(vararg keys: Int) = keys.forEach {
        instrumentation.sendKeyDownUpSync(it)
        instrumentation.waitForIdleSync()
        Thread.sleep(150)
    }

    /** What Android sees of the screen, dialogs included. */
    private fun nodes(from: AccessibilityNodeInfo? = instrumentation.uiAutomation.rootInActiveWindow): List<AccessibilityNodeInfo> =
        if (from == null) emptyList() else listOf(from) + (0 until from.childCount).flatMap { i -> from.getChild(i)?.let(::nodes).orEmpty() }

    private fun words(node: AccessibilityNodeInfo) =
        nodes(node).mapNotNull { it.text?.toString() }.filter { t -> t.none { it in '\ue000'..'\uf8ff' } }

    /** The line that has the focus, by its first text. */
    private fun focused(): String? = nodes().filter { it.isFocused }.firstNotNullOfOrNull { words(it).firstOrNull() }

    private fun waitFocus(text: String) = wait("the focus on $text") { focused() == text }

    private fun shows(text: String) = nodes().any { it.text?.contains(text) == true }

    private fun field() = nodes().firstOrNull { it.isEditable }

    private fun type(text: String) {
        wait("the field") { field() != null }
        val what = Bundle().apply { putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, text) }
        assertTrue(field()!!.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, what))
        wait("the text") { field()?.text?.toString()?.length == text.length }
        // The keyboard of a TV keeps the arrow keys, until one goes back from it.
        val end = System.currentTimeMillis() + 3000
        while (!keyboard() && System.currentTimeMillis() < end) Thread.sleep(100)
        if (keyboard()) {
            press(back)
            wait("the keyboard to go") { !keyboard() }
        }
        press(down)
    }

    private fun keyboard() = instrumentation.uiAutomation.windows.any { it.type == AccessibilityWindowInfo.TYPE_INPUT_METHOD }

    private val ok = KeyEvent.KEYCODE_DPAD_CENTER
    private val up = KeyEvent.KEYCODE_DPAD_UP
    private val down = KeyEvent.KEYCODE_DPAD_DOWN
    private val back = KeyEvent.KEYCODE_BACK
    private val menu = KeyEvent.KEYCODE_MENU

    /** Down until this line has the focus. */
    private fun reach(text: String, key: Int = down) {
        wait(text) { shows(text) }
        repeat(12) {
            val now = focused()
            if (now == text) return
            press(key)
            // Android tells a little later where the focus went.
            val end = System.currentTimeMillis() + 1500
            while (focused() == now && System.currentTimeMillis() < end) Thread.sleep(50)
        }
        assertEquals(text, focused())
    }

    private fun openFilms() {
        wait("the clouds") { shows("box") }
        if (focused() != "box") { repeat(8) { press(up) }; reach("box") }
        press(ok)
        waitFocus("Films")
        press(ok)
        waitFocus("Old")
    }

    private fun entry(place: String): Entry = runBlocking { engine.list(parent(place)).first { it.place == place } }

    @Test
    fun a_remote_control_is_enough() {
        ActivityScenario.launch(MainActivity::class.java).use {
            openFilms()
            // Into a folder and back, to where one came from.
            press(ok)
            wait("the empty folder") { shows("This folder is empty.") }
            press(back)
            waitFocus("Old")

            // A film, which is remembered.
            reach(film)
            press(ok)
            val place = "box:Films/$film"
            wait("the film", 40) { entry(place).seen > 3000 }
            press(KeyEvent.KEYCODE_DPAD_RIGHT)
            Thread.sleep(1500)
            press(back)
            wait("the list") { runCatching { focused() == film }.getOrDefault(false) }
            assertTrue("${entry(place).seen}", entry(place).seen > 25_000)
            assertEquals(60_000.0, entry(place).length.toDouble(), 1000.0)

            // Another name.
            reach("Zoo.txt")
            press(menu)
            reach("Rename")
            press(ok)
            type("Zebra?.txt")
            waitFocus("Rename")
            press(ok)
            waitFocus("Zebra?.txt")
            assertTrue(File(cloud, "Films/Zebra?.txt").exists())

            // Gone only after a question, which starts at "Cancel".
            press(menu)
            reach("Delete")
            press(ok)
            waitFocus("Cancel")
            assertTrue(shows("Delete Zebra?.txt?"))
            press(down, ok)
            waitFocus("Goa #1 100% é नाव.srt")
            assertEquals(false, File(cloud, "Films/Zebra?.txt").exists())
        }
    }

    @Test
    fun a_lost_network_is_said_and_can_be_tried_again() {
        ActivityScenario.launch(MainActivity::class.java).use {
            openFilms()
            server.destroyForcibly().waitFor()
            press(ok)
            wait("what went wrong", 90) { shows("Try again") }
            waitFocus("Try again")
            serve()
            press(ok)
            wait("the folder", 60) { shows("This folder is empty.") }
        }
    }

    /** Home during "Loading…". */
    @Test
    fun a_film_never_starts_behind_the_screen() {
        val place = "box:Films/$film"
        val cloudId = Regex("pid=(\\d+)").find(server.toString())!!.groupValues[1].toInt()
        // The cloud answers, but only later.
        Os.kill(cloudId, OsConstants.SIGSTOP)
        val open = Intent(context, PlayerActivity::class.java).putExtra(PlayerActivity.PLACE, place)
        ActivityScenario.launch<PlayerActivity>(open).use {
            it.moveToState(Lifecycle.State.CREATED)
            Os.kill(cloudId, OsConstants.SIGCONT)
            Thread.sleep(6_000)
            it.onActivity { a ->
                val all = a.findViewById<ViewGroup>(android.R.id.content).getChildAt(0) as ViewGroup
                assertNull("it plays where nobody sees it", (all.getChildAt(0) as PlayerView).player)
            }
            it.moveToState(Lifecycle.State.RESUMED)
            wait("the film", 40) { entry(place).seen > 3000 }
        }
    }

    @Test
    fun only_what_can_not_play_is_refused() {
        fun tracks(vararg all: Pair<String, Int>) = Tracks(all.map { (type, support) ->
            Tracks.Group(TrackGroup(Format.Builder().setSampleMimeType(type).build()), false, intArrayOf(support), booleanArrayOf(true))
        })
        // A little more than the device promises, which usually plays.
        assertTrue(tracks("video/avc" to C.FORMAT_EXCEEDS_CAPABILITIES).plays(C.TRACK_TYPE_VIDEO))
        assertTrue(tracks("video/avc" to C.FORMAT_HANDLED).plays(C.TRACK_TYPE_VIDEO))
        assertEquals(false, tracks("video/avc" to C.FORMAT_UNSUPPORTED_SUBTYPE).plays(C.TRACK_TYPE_VIDEO))
        assertEquals(false, tracks("audio/mpeg" to C.FORMAT_HANDLED).plays(C.TRACK_TYPE_VIDEO))
    }

    @Test
    fun other_players_are_found_for_rare_files() {
        for (name in listOf("a.m2ts", "a.MTS", "a.vob", "a.ts", "a.flv")) assertTrue(name, mime(name, Kind.VIDEO).startsWith("video/"))
        for (name in listOf("a.ape", "a.opus", "a.m4b")) assertTrue(name, mime(name, Kind.AUDIO).startsWith("audio/"))
        assertEquals("text/plain", mime("a.txt", Kind.OTHER))
    }

    /** The door for remotes. */
    @Test
    fun nobody_can_knock_after_home() {
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            scenario.onActivity { a -> a.setContent { AppTheme { AddScreen(engine) {} } } }
            val address = Regex("\\d+\\.\\d+\\.\\d+\\.\\d+:(\\d+)")
            fun port() = nodes().firstNotNullOfOrNull { n -> n.text?.let { address.find(it) } }?.groupValues?.get(1)?.toInt()
            fun open(port: Int) = runCatching { Socket("127.0.0.1", port).close() }.isSuccess
            wait("the address") { port() != null }
            val door = port()!!
            assertTrue(open(door))
            scenario.moveToState(Lifecycle.State.CREATED)
            wait("the door to close", 5) { !open(door) }
            scenario.moveToState(Lifecycle.State.RESUMED)
            wait("the door to open again") { port()?.let(::open) == true }
        }
    }

    @Test
    fun downloads_are_kept_and_play() = runBlocking {
        engine.download("box:Films", true)
        DownloadService.start(context)
        wait("the download") { engine.downloads().all { it.state == Progress.DONE } }
        val here = "${engine.downloadsPlace()}/box/Films/$film"
        assertArrayEquals(asset("film.mp4"), File(here).readBytes())
        val list = engine.playlist(here)
        assertEquals("Goa #1 100% é नाव.srt", list.tracks[list.start].subtitles.single().name)
        // Nobody else can read it.
        assertTrue(here.startsWith(context.filesDir.path))
    }

    private fun ParcelFileDescriptor.at(offset: Long, size: Int) = ByteArray(size).also {
        var got = 0
        Os.lseek(fileDescriptor, offset, OsConstants.SEEK_SET)
        while (got < size) got += Os.read(fileDescriptor, it, got, size - got).also { n -> check(n > 0) }
    }

    @Test
    fun another_app_reads_only_what_it_is_offered() {
        val bytes = asset("film.mp4")
        val uri = FileProvider.offer(context, entry("box:Films/$film"))
        context.contentResolver.openFileDescriptor(uri, "r")!!.use { fd ->
            assertEquals(bytes.size.toLong(), fd.statSize)
            for (from in listOf(100_000, 7, 0, 50_000)) {
                assertArrayEquals(bytes.copyOfRange(from, from + 9000), fd.at(from.toLong(), 9000))
            }
        }
        assertEquals("video/mp4", context.contentResolver.getType(uri))
        assertThrows(Exception::class.java) { context.contentResolver.openFileDescriptor(uri, "rw") }
        val other = Uri.parse("content://${context.packageName}.file/1234/box:Films%2FZoo.txt")
        assertThrows(FileNotFoundException::class.java) { context.contentResolver.openFileDescriptor(other, "r") }
    }

    /** Asked directly, because it is switched off until one switches it on. */
    @Test
    fun the_file_picker_can_only_read_clouds() {
        val authority = "${context.packageName}.clouds"
        val part = ComponentName(context, CloudProvider::class.java)
        context.packageManager.setComponentEnabledSetting(part, PackageManager.COMPONENT_ENABLED_STATE_DEFAULT, PackageManager.DONT_KILL_APP)
        assertNull(context.packageManager.resolveContentProvider(authority, 0))
        val clouds = CloudProvider()
        val info = android.content.pm.ProviderInfo().apply {
            this.authority = authority
            exported = true
            grantUriPermissions = true
            readPermission = android.Manifest.permission.MANAGE_DOCUMENTS
            writePermission = android.Manifest.permission.MANAGE_DOCUMENTS
        }
        clouds.attachInfo(context, info)
        fun names(id: String) = clouds.queryChildDocuments(id, null, null as String?).use { c ->
            generateSequence { if (c.moveToNext()) c.getString(c.getColumnIndexOrThrow(Document.COLUMN_DISPLAY_NAME)) else null }.toList()
        }
        assertTrue(names("top").contains("box"))
        assertEquals(listOf("Films"), names("box:"))
        assertTrue(names("box:Films").contains(film))
        clouds.openDocument("box:Films/$film", "r", null).use {
            assertArrayEquals(asset("film.mp4").copyOfRange(60_000, 70_000), it.at(60_000, 10_000))
        }
        clouds.queryDocument("box:Films/$film", null).use {
            assertTrue(it.moveToFirst())
            assertEquals(0, it.getInt(it.getColumnIndexOrThrow(Document.COLUMN_FLAGS)))
        }
        assertThrows(UnsupportedOperationException::class.java) { clouds.openDocument("box:Films/$film", "w", null) }
        // The settings of rclone are in this folder, with every password.
        val own = context.filesDir.path
        assertThrows(FileNotFoundException::class.java) { clouds.openDocument("$own/rclone.conf", "r", null) }
        val told = clouds.queryChildDocuments(own, null, null as String?)
        assertEquals(0, told.count)
        assertTrue(told.extras.getString(DocumentsContract.EXTRA_ERROR)!!.isNotEmpty())
    }

    @Test
    fun an_encrypted_config_asks_for_its_password() {
        val file = File(context.cacheDir, "encrypted.conf").apply { writeBytes(asset("encrypted.conf")) }
        val picked = object : ActivityResultRegistryOwner {
            override val activityResultRegistry = object : ActivityResultRegistry() {
                override fun <I, O> onLaunch(code: Int, contract: ActivityResultContract<I, O>, input: I, options: ActivityOptionsCompat?) {
                    dispatchResult(code, Uri.fromFile(file))
                }
            }
        }
        var added: List<String>? = null
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            scenario.onActivity { a ->
                a.setContent {
                    CompositionLocalProvider(LocalActivityResultRegistryOwner provides picked) {
                        AppTheme { AddScreen(engine, canPick = true) { added = it } }
                    }
                }
            }
            reach("Open an rclone.conf file…")
            press(ok)
            wait("the question") { shows("This file has a password") }
            type("wrong")
            waitFocus("Open")
            press(ok)
            wait("the refusal") { shows("That password is not right.") }
            type("open sesame")
            waitFocus("Open")
            press(ok)
            wait("the new cloud") { added != null }
        }
        assertEquals(listOf("boxed"), added)
        assertTrue(runBlocking { engine.remotes() }.any { it.name == "boxed" })
        assertEquals("nothing is left of the file", false, File(context.cacheDir, "incoming.conf").exists())
    }
}
