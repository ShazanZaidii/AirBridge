package com.shazan.airbridge.clipboard

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.DocumentsContract
import android.util.Log
import com.shazan.airbridge.connection.ConnectionHub
import com.shazan.airbridge.connection.pairing.PairStore
import java.util.concurrent.Executors

/**
 * Screenshots go to the computers' clipboards as soon as they are taken. Phones don't put them on their own clipboard (what
 * Gboard shows is its own list), so AirBridge reads the one folder the user picked for this, and nothing else on the phone.
 */
object Screenshots {
    private const val TAG = "AirBridge.Shots"
    private const val PREF = "SCREENSHOT_FOLDER"
    /** A picture older than this isn't the screenshot that was just taken. */
    private const val FRESH_MS = 12_000L
    private val worker = Executors.newSingleThreadExecutor { r -> Thread(r, "screenshots").apply { isDaemon = true } }
    private val prefs by lazy { ConnectionHub.app.getSharedPreferences("AirBridgePrefs", Context.MODE_PRIVATE) }
    private var last: String? = null

    /** The folder the user picked, while Android still lets us read it. */
    val folder: Uri? get() {
        val u = prefs.getString(PREF, null)?.let(Uri::parse) ?: return null
        return u.takeIf { t -> ConnectionHub.app.contentResolver.persistedUriPermissions.any { it.uri == t && it.isReadPermission } }
    }

    val on: Boolean get() = folder != null

    /** Opens the picker in the folder most phones use. */
    fun pickerStart(): Uri = DocumentsContract.buildDocumentUri("com.android.externalstorage.documents", "primary:Pictures/Screenshots")

    fun use(tree: Uri) {
        forget()
        ConnectionHub.app.contentResolver.takePersistableUriPermission(tree, Intent.FLAG_GRANT_READ_URI_PERMISSION)
        prefs.edit().putString(PREF, tree.toString()).apply()
        worker.execute { last = newest(tree)?.name } // what is there already isn't new
    }

    fun forget() {
        folder?.let { try { ConnectionHub.app.contentResolver.releasePersistableUriPermission(it, Intent.FLAG_GRANT_READ_URI_PERMISSION) } catch (_: Exception) {} }
        prefs.edit().remove(PREF).apply()
    }

    private class Shot(val uri: Uri, val name: String, val at: Long, val size: Long)

    /** A picture was saved somewhere on the phone: if it is a new screenshot, send it. Any thread. */
    fun look() {
        val tree = folder ?: return
        worker.execute {
            // It is announced when the file is made, before everything is in it.
            var seen = -1L
            repeat(8) {
                val s = try { newest(tree) } catch (e: Exception) { Log.w(TAG, "folder can't be read: ${e.javaClass.simpleName}"); return@execute }
                if (s == null || s.name == last || System.currentTimeMillis() - s.at > FRESH_MS) { Thread.sleep(250); return@repeat }
                if (s.size > 0 && s.size == seen) {
                    last = s.name
                    val to = ConnectionHub.readySessions().filter { "clip_media" in it.peerCaps && it.peerId?.let { id -> !PairStore.isClipboardOff(id) } != false }
                    to.forEach { it.xfer.send(listOf(s.uri), clip = true) }
                    Log.i(TAG, "new screenshot (${s.size / 1024} KB) to ${to.size} computer(s)")
                    return@execute
                }
                seen = s.size
                Thread.sleep(200)
            }
        }
    }

    private fun newest(tree: Uri): Shot? {
        val dir = DocumentsContract.buildChildDocumentsUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree))
        var best: Shot? = null
        ConnectionHub.app.contentResolver.query(dir, arrayOf(DocumentsContract.Document.COLUMN_DOCUMENT_ID, DocumentsContract.Document.COLUMN_DISPLAY_NAME,
            DocumentsContract.Document.COLUMN_LAST_MODIFIED, DocumentsContract.Document.COLUMN_SIZE, DocumentsContract.Document.COLUMN_MIME_TYPE), null, null, null)?.use { c ->
            while (c.moveToNext()) {
                val name = c.getString(1) ?: continue
                val at = c.getLong(2)
                if (name.startsWith(".") || c.getString(4)?.startsWith("image/") != true || at <= (best?.at ?: 0L)) continue
                best = Shot(DocumentsContract.buildDocumentUriUsingTree(tree, c.getString(0)), name, at, c.getLong(3))
            }
        }
        return best
    }
}
