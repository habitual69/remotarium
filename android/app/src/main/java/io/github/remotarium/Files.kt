package io.github.remotarium

import android.content.ActivityNotFoundException
import android.content.ContentProvider
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.database.Cursor
import android.database.MatrixCursor
import android.net.Uri
import android.os.Bundle
import android.os.CancellationSignal
import android.os.Handler
import android.os.HandlerThread
import android.os.ParcelFileDescriptor
import android.os.ProxyFileDescriptorCallback
import android.os.storage.StorageManager
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import android.provider.DocumentsContract.Root
import android.provider.DocumentsProvider
import android.provider.OpenableColumns
import android.system.ErrnoException
import android.system.OsConstants
import android.webkit.MimeTypeMap
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import uniffi.rt_mobile.Entry
import uniffi.rt_mobile.Kind
import java.io.FileNotFoundException
import java.io.IOException
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URL
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap

fun mime(name: String, kind: Kind = Kind.OTHER): String =
    MimeTypeMap.getSingleton().getMimeTypeFromExtension(name.substringAfterLast('.', "").lowercase()) ?: when (kind) {
        // Android doesn't know every ending, but other players ask for any film.
        Kind.VIDEO -> "video/*"
        Kind.AUDIO -> "audio/*"
        else -> "application/octet-stream"
    }

/** Reads a stream of rclone like a file. Reading on where the last read ended needs no new request. */
private class RemoteFile(private val url: String, private val size: Long, private val thread: HandlerThread) : ProxyFileDescriptorCallback() {
    private var connection: HttpURLConnection? = null
    private var body: InputStream? = null
    private var at = 0L

    override fun onGetSize() = size

    override fun onRead(offset: Long, wanted: Int, data: ByteArray): Int {
        val length = minOf(wanted.toLong(), size - offset).toInt()
        if (length <= 0) return 0
        try {
            if (body == null || offset != at) seek(offset)
            var got = 0
            while (got < length) {
                val n = body!!.read(data, got, length - got)
                if (n < 0) throw IOException("the file ended early")
                got += n
            }
            at = offset + got
            return got
        } catch (e: IOException) {
            close()
            android.util.Log.w("Remotarium", "a remote file at $offset", e)
            throw ErrnoException("read", OsConstants.EIO, e)
        }
    }

    private fun seek(offset: Long) {
        close()
        val c = URL(url).openConnection() as HttpURLConnection
        connection = c
        c.connectTimeout = 15_000
        c.readTimeout = 60_000
        c.setRequestProperty("Range", "bytes=$offset-")
        val answer = c.responseCode
        if (answer != 206 && !(answer == 200 && offset == 0L)) throw IOException("the server said $answer")
        body = c.inputStream
        at = offset
    }

    private fun close() {
        connection?.disconnect()
        connection = null
        body = null
    }

    override fun onRelease() {
        close()
        thread.quitSafely()
    }
}

/** For the threads on which Android asks a provider. They may wait. */
private fun <T> Context.wait(work: suspend () -> T): T = try {
    runBlocking { withTimeout(60_000) { work() } }
} catch (e: Exception) {
    throw FileNotFoundException(e.words())
}

private fun Context.openRemote(place: String, size: Long, mode: String): ParcelFileDescriptor {
    if (mode != "r") throw UnsupportedOperationException("read only")
    // Such as a document of Google Docs.
    if (size < 0) throw FileNotFoundException("This file has no fixed size, so other apps can't open it.")
    val url = wait { app.engine().stream(place) }
    val thread = HandlerThread("remote file").apply { start() }
    val storage = getSystemService(StorageManager::class.java)
    return storage.openProxyFileDescriptor(ParcelFileDescriptor.MODE_READ_ONLY, RemoteFile(url, size, thread), Handler(thread.looper))
}

/** Whether an app can do this. On a TV Android has stand-ins, which only say that no app can. */
fun Context.handles(what: Intent) =
    packageManager.queryIntentActivities(what, 0).any { !it.activityInfo.packageName.endsWith(".frameworkpackagestubs") }

/** Lets a person choose another app for this file. Returns what went wrong. */
fun Context.openWith(e: Entry): String? {
    val uri = FileProvider.offer(this, e)
    val view = Intent(Intent.ACTION_VIEW).setDataAndType(uri, mime(e.name, e.kind)).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    if (!handles(view)) return "No app on this device opens this kind of file."
    return try {
        startActivity(Intent.createChooser(view, e.name))
        null
    } catch (x: ActivityNotFoundException) {
        "No app on this device opens this kind of file."
    }
}

/** Hands over single files, under names that nobody can guess. */
class FileProvider : ContentProvider() {
    companion object {
        private val offered = ConcurrentHashMap<String, Entry>()

        fun offer(context: Context, e: Entry): Uri {
            val id = UUID.randomUUID().toString()
            offered[id] = e
            return Uri.Builder().scheme("content").authority("${context.packageName}.file").appendPath(id).appendPath(e.name).build()
        }
    }

    private fun entry(uri: Uri) = uri.pathSegments.firstOrNull()?.let { offered[it] } ?: throw FileNotFoundException("no longer offered")

    override fun onCreate() = true
    override fun getType(uri: Uri): String? = runCatching { entry(uri).let { mime(it.name, it.kind) } }.getOrNull()
    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
        val e = entry(uri)
        return context!!.openRemote(e.place, e.size, mode)
    }

    override fun query(uri: Uri, projection: Array<String>?, selection: String?, args: Array<String>?, order: String?): Cursor {
        val e = entry(uri)
        val columns = projection ?: arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE)
        return MatrixCursor(columns).apply {
            addRow(columns.map { if (it == OpenableColumns.DISPLAY_NAME) e.name else if (it == OpenableColumns.SIZE) e.size else null })
        }
    }

    override fun insert(uri: Uri, values: ContentValues?): Uri? = throw UnsupportedOperationException()
    override fun update(uri: Uri, values: ContentValues?, where: String?, args: Array<String>?) = throw UnsupportedOperationException()
    override fun delete(uri: Uri, where: String?, args: Array<String>?) = throw UnsupportedOperationException()
}

/** The clouds in Android's file picker. Read only. */
class CloudProvider : DocumentsProvider() {
    private companion object {
        const val TOP = "top"
        val ROOT = arrayOf(Root.COLUMN_ROOT_ID, Root.COLUMN_DOCUMENT_ID, Root.COLUMN_TITLE, Root.COLUMN_FLAGS, Root.COLUMN_ICON)
        val DOCUMENT = arrayOf(
            Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE,
            Document.COLUMN_SIZE, Document.COLUMN_LAST_MODIFIED, Document.COLUMN_FLAGS,
        )
    }

    /** What was listed lately, because Android asks again for each single file. */
    private val known = ConcurrentHashMap<String, Entry>()

    override fun onCreate() = true

    override fun queryRoots(projection: Array<String>?): Cursor = MatrixCursor(projection ?: ROOT).apply {
        newRow().add(Root.COLUMN_ROOT_ID, "clouds").add(Root.COLUMN_DOCUMENT_ID, TOP)
            .add(Root.COLUMN_TITLE, "Remotarium").add(Root.COLUMN_FLAGS, 0).add(Root.COLUMN_ICON, R.mipmap.icon)
    }

    private fun MatrixCursor.folder(id: String, name: String) {
        newRow().add(Document.COLUMN_DOCUMENT_ID, id).add(Document.COLUMN_DISPLAY_NAME, name)
            .add(Document.COLUMN_MIME_TYPE, Document.MIME_TYPE_DIR).add(Document.COLUMN_FLAGS, 0)
    }

    private fun MatrixCursor.entry(e: Entry) {
        if (e.kind == Kind.FOLDER) return folder(e.place, e.name)
        newRow().add(Document.COLUMN_DOCUMENT_ID, e.place).add(Document.COLUMN_DISPLAY_NAME, e.name)
            .add(Document.COLUMN_MIME_TYPE, mime(e.name)).add(Document.COLUMN_SIZE, e.size.takeIf { it >= 0 })
            .add(Document.COLUMN_LAST_MODIFIED, e.modified).add(Document.COLUMN_FLAGS, 0)
    }

    private fun list(place: String): List<Entry> {
        val all = context!!.wait { context!!.app.engine().list(place) }
        if (known.size > 20_000) known.clear()
        all.forEach { known[it.place] = it }
        return all
    }

    private fun find(id: String): Entry {
        check(id)
        return known[id] ?: list(parent(id)).firstOrNull { it.place == id } ?: throw FileNotFoundException("no longer there")
    }

    /** Only clouds. Never the files of this app. */
    private fun check(id: String) {
        if (id.startsWith("/") || !id.contains(':')) throw FileNotFoundException("not a cloud")
    }

    override fun queryDocument(id: String, projection: Array<String>?): Cursor = MatrixCursor(projection ?: DOCUMENT).apply {
        when {
            id == TOP -> folder(TOP, "Remotarium")
            id.endsWith(":") -> folder(id, id.dropLast(1))
            else -> entry(find(id))
        }
    }

    override fun queryChildDocuments(id: String, projection: Array<String>?, order: String?): Cursor {
        val cursor = object : MatrixCursor(projection ?: DOCUMENT) {
            var why: String? = null
            override fun getExtras() = Bundle().apply { why?.let { putString(DocumentsContract.EXTRA_ERROR, it) } }
        }
        try {
            if (id == TOP) {
                context!!.wait { context!!.app.engine().remotes() }.forEach { cursor.folder(it.place, it.name) }
            } else {
                check(id)
                list(id).forEach { cursor.entry(it) }
            }
        } catch (e: FileNotFoundException) {
            cursor.why = e.message
        }
        return cursor
    }

    override fun openDocument(id: String, mode: String, signal: CancellationSignal?): ParcelFileDescriptor {
        val e = find(id)
        return context!!.openRemote(e.place, e.size, mode)
    }
}
