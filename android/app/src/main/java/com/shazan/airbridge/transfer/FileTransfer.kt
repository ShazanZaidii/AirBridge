package com.shazan.airbridge.transfer

import com.shazan.airbridge.clipboard.ClipMedia
import com.shazan.airbridge.clipboard.ClipStore
import com.shazan.airbridge.clipboard.ClipboardSync
import android.Manifest
import android.app.DownloadManager
import android.app.PendingIntent
import android.content.ContentResolver
import android.content.ContentUris
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.media.MediaScannerConnection
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.os.StatFs
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.util.Log
import android.webkit.MimeTypeMap
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import com.shazan.airbridge.R
import com.shazan.airbridge.app.AirBridgeService
import com.shazan.airbridge.connection.ConnectionHub
import com.shazan.airbridge.connection.TransferUi
import com.shazan.airbridge.connection.pairing.PairStore
import com.shazan.airbridge.connection.session.Protocol
import com.shazan.airbridge.connection.session.Session
import com.shazan.airbridge.connection.session.str
import com.shazan.airbridge.connection.transport.link.LinkManager
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.util.Locale
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicLong

/**
 * Per-session file transfer (§6): streaming 512 KiB chunks, receiver-driven window, writes on a
 * per-transfer writer thread fed by a bounded queue so the network reader never touches disk.
 */
class FileTransfer(private val s: Session) {
    companion object {
        private const val TAG = "AirBridge.Xfer"
        private val senders = Executors.newCachedThreadPool { r -> Thread(r, "airbridge-xfer-send").apply { isDaemon = true } }
        private val notifIds = AtomicInteger(5000)
        private const val QUEUE_HIGH_WATER = 2L * 1024 * 1024
        private const val STALL_MS = 30_000L
        private const val MAX_WINDOW = 64L * 1024 * 1024
        private const val UI_INTERVAL_MS = 400L
        private val DONE = Any()
        private val CANCEL = Any()
    }

    private class XferError(msg: String) : Exception(msg)

    private val ctx: Context get() = ConnectionHub.app
    private val nextId = AtomicInteger(1)
    private val outgoing = ConcurrentHashMap<Int, Outgoing>()
    private val incoming = ConcurrentHashMap<Int, Incoming>()
    private val peerName: String get() = s.peerName.ifBlank { ConnectionHub.app.getString(com.shazan.airbridge.R.string.xf_device) }

    // ================= control =================

    fun onControl(t: String, m: JSONObject) {
        val id = m.optInt("id", -1)
        if (id < 0) return
        when (t) {
            "xfer_offer" -> onOffer(id, m)
            "xfer_done" -> incoming[id]?.enqueue(DONE)
            "xfer_accept" -> outgoing[id]?.update {
                accepted = true
                window = m.optLong("window", Protocol.RECV_WINDOW).coerceIn(1L, MAX_WINDOW)
                pace.fine = m.optLong("ack", Long.MAX_VALUE) <= Pacer.ACK_EVERY
            }
            "xfer_reject" -> outgoing[id]?.update { rejected = m.str("reason") ?: "user" }
            "xfer_ack" -> outgoing[id]?.update {
                val r = m.optLong("received", 0)
                if (r > acked) { acked = r; lastProgressAt = System.currentTimeMillis(); pace.acked(r, System.nanoTime() / 1e9) }
            }
            "xfer_complete" -> outgoing[id]?.update { complete = m }
            // `dir` is from the canceller's view: its "out" is our incoming. Missing → match either.
            "xfer_cancel" -> {
                val reason = m.str("reason") ?: "user"
                val dir = m.str("dir")
                if (dir != "out") outgoing[id]?.update { cancelled = reason }
                if (dir != "in") incoming[id]?.cancel(reason, tellPeer = false)
            }
        }
    }

    fun onChunk(frame: ByteArray) {
        val c = Protocol.parseChunk(frame) ?: return
        val inc = incoming[c.xferId] ?: return // unknown / cancelled: ignore
        inc.onChunk(c)
    }

    fun onSessionClosed() {
        outgoing.values.forEach { it.update { if (cancelled == null) cancelled = "disconnect" } }
        incoming.values.forEach { it.cancel("disconnect", tellPeer = false) }
    }

    /** User pressed Cancel on a notification. */
    fun cancelLocal(id: Int, isIncoming: Boolean) {
        // Say so at once, on the notification and the card: the partial file is cleaned up afterwards.
        val key = "${s.peerId}:${if (isIncoming) "in" else "out"}:$id"
        ConnectionHub.transfers.value[key]?.let { ConnectionHub.putTransfer(it.copy(cancelling = true)) }
        if (isIncoming) incoming[id]?.let { inc ->
            TransferNotifs.cancelling(ctx, inc.notifId, true, peerName)
            inc.cancel("user", tellPeer = true)
        }
        else outgoing[id]?.let { o ->
            TransferNotifs.cancelling(ctx, o.notifId, false, peerName)
            o.update { cancelled = "user" }
            s.send(cancelMsg(id, "out", "user"))
        }
    }

    private fun cancelMsg(id: Int, dir: String, reason: String) =
        Protocol.withReason("xfer_cancel", reason).put("id", id).put("dir", dir)

    /** "Cancel" on the notification opens a small "Are you sure?" first (see [com.shazan.airbridge.transfer.TransferCancelActivity]). */
    private fun cancelAction(id: Int, isIncoming: Boolean, file: String): NotificationCompat.Action {
        val i = Intent(ctx, com.shazan.airbridge.transfer.TransferCancelActivity::class.java)
            .putExtra(com.shazan.airbridge.transfer.TransferCancelActivity.EXTRA_PEER, s.peerId)
            .putExtra(com.shazan.airbridge.transfer.TransferCancelActivity.EXTRA_ID, id)
            .putExtra(com.shazan.airbridge.transfer.TransferCancelActivity.EXTRA_INCOMING, isIncoming)
            .putExtra(com.shazan.airbridge.transfer.TransferCancelActivity.EXTRA_FILE, file)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP)
        val pi = PendingIntent.getActivity(ctx, id * 2 + (if (isIncoming) 1 else 0) + (s.peerId.hashCode() and 0xFFFF) * 4096, i,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
        return NotificationCompat.Action(0, ConnectionHub.app.getString(com.shazan.airbridge.R.string.cancel), pi)
    }

    // ================= sending =================

    /** [fast] = the user asked for "Send fast": upgrade to a Wi-Fi Direct link first if the peer can host one. */
    fun send(uris: List<Uri>, fast: Boolean = false, clip: Boolean = false) {
        if (uris.isEmpty()) return
        if (clip && s.peerId?.let { PairStore.isClipboardOff(it) } == true) return
        senders.execute { prepareAndSend(uris, fast, clip) }
    }

    /** True while any transfer runs on this session (keeps a link from going idle). */
    fun isBusy(): Boolean = outgoing.isNotEmpty() || incoming.isNotEmpty()

    /**
     * Describe the files, then (§10.1) hold the `xfer_offer` until an upgraded link session is ready
     * if [LinkPolicy] says so, and send on whichever session [LinkManager.prepareSend] returns.
     */
    private fun prepareAndSend(uris: List<Uri>, fast: Boolean, clip: Boolean = false) {
        val srcs = try { uris.map { describe(it) } } catch (e: Exception) {
            Log.w(TAG, "describe failed: ${e.message}")
            if (clip) return // a clipboard transfer is quiet
            ConnectionHub.putTransfer(TransferUi("${s.peerId}:out:prep${System.nanoTime()}", false, peerName, "", 0, uris.size, 0, 0, 0,
                result = ConnectionHub.app.getString(com.shazan.airbridge.R.string.xf_failed_detail, ConnectionHub.app.getString(com.shazan.airbridge.R.string.xf_cant_read, e.message ?: ""))))
            return
        }
        if (clip) {
            // docs/protocol.md 5.1: only small items go over the clipboard, and never through a link upgrade.
            if (!ClipMedia.allowed(srcs.map { it.size }, ClipMedia.isImage(srcs.map { it.mime }))) {
                Log.i(TAG, "clipboard item over the limit (${srcs.size} item(s)), not sent")
                srcs.forEach { it.tmp?.delete() }
                return
            }
            s.xfer.runSend(srcs, clip = true)
            return
        }
        val total = srcs.sumOf { it.size }
        val holdKey = "${s.peerId}:out:link"
        val target = try {
            LinkManager.prepareSend(s, total, fast) {
                ConnectionHub.putTransfer(TransferUi(holdKey, false, peerName, ConnectionHub.app.getString(com.shazan.airbridge.R.string.xf_wfd_setup), 0, srcs.size, 0, total, 0))
            }
        } catch (e: Exception) {
            Log.w(TAG, "link upgrade", e); s
        } finally {
            ConnectionHub.removeTransfer(holdKey)
        }
        target.xfer.runSend(srcs)
    }

    private class Src(val uri: Uri, val tmp: File?, val name: String, val size: Long, val mime: String?)

    private class Outgoing(val id: Int) {
        val lock = Object()
        var accepted = false
        var rejected: String? = null
        var window = Protocol.RECV_WINDOW
        val pace = Pacer()
        var acked = 0L
        var lastProgressAt = System.currentTimeMillis()
        var complete: JSONObject? = null
        var cancelled: String? = null
        var notifId = 0
        fun update(block: Outgoing.() -> Unit) = synchronized(lock) { block(); lock.notifyAll() }
    }

    private fun runSend(srcs: List<Src>, clip: Boolean = false) {
        val notifId = notifIds.incrementAndGet()
        val id = nextId.getAndIncrement()
        val key = "${s.peerId}:out:$id"
        val o = Outgoing(id).also { it.notifId = notifId }
        outgoing[id] = o
        TransferLocks.acquire(ctx)
        try {
            val total = srcs.sumOf { it.size }
            val files = JSONArray()
            srcs.forEachIndexed { i, f ->
                files.put(JSONObject().put("i", i).put("name", f.name).put("size", f.size).apply { f.mime?.let { put("mime", it) } })
            }
            val offer = Protocol.msg("xfer_offer").put("id", id).put("files", files).put("total", total).put("ack", Pacer.ACK_EVERY)
            if (clip) offer.put("clip", true) // docs/protocol.md 5.1
            if (!s.send(offer)) throw XferError("not connected")
            val started = System.currentTimeMillis()
            var lastUi = 0L
            fun ui(filesDone: Int, name: String, force: Boolean = false) {
                if (clip) return // a clipboard transfer is quiet: no card, no notification
                val now = System.currentTimeMillis()
                if (!force && now - lastUi < UI_INTERVAL_MS) return
                lastUi = now
                val acked = synchronized(o.lock) { o.acked }
                val bps = if (now > started) acked * 1000 / (now - started) else 0
                ConnectionHub.putTransfer(TransferUi(key, false, peerName, name, filesDone, srcs.size, acked, total, bps))
                progressNotification(notifId, false, name, filesDone, srcs.size, acked, total, bps, cancelAction(id, false, name))
            }
            ui(0, srcs.firstOrNull()?.name ?: "", force = true)

            synchronized(o.lock) {
                val deadline = System.currentTimeMillis() + 30_000
                while (!o.accepted && o.rejected == null) {
                    checkAlive(o)
                    val left = deadline - System.currentTimeMillis()
                    if (left <= 0) throw XferError(ConnectionHub.app.getString(com.shazan.airbridge.R.string.xf_no_answer, peerName))
                    o.lock.wait(left.coerceAtMost(500))
                }
                o.rejected?.let { throw XferError(if (it == "disk") ConnectionHub.app.getString(com.shazan.airbridge.R.string.xf_no_space, peerName) else ConnectionHub.app.getString(com.shazan.airbridge.R.string.xf_rejected, it)) }
                o.lastProgressAt = System.currentTimeMillis()
            }

            val sendStart = System.currentTimeMillis() // accepted: the transfer itself starts now
            val window = synchronized(o.lock) { o.window }
            val chunkSize = minOf(Protocol.CHUNK_SIZE.toLong(), window).toInt() // never exceed a tiny window
            val buf = ByteArray(chunkSize)
            var sent = 0L
            srcs.forEachIndexed { i, f ->
                openSrc(f).use { input ->
                    var off = 0L
                    while (off < f.size) {
                        val want = minOf(if (InputActivity.busy) minOf(chunkSize, Pacer.SMALL_CHUNK).toLong() else chunkSize.toLong(), f.size - off).toInt()
                        val n = readFully(input, buf, want)
                        if (n < want) throw XferError(ConnectionHub.app.getString(com.shazan.airbridge.R.string.xf_changed, f.name))
                        synchronized(o.lock) {
                            while (true) {
                                checkAlive(o)
                                val windowOk = sent + n - o.acked <= minOf(o.window, maxOf(o.pace.limit(InputActivity.busy), n.toLong()))
                                if (windowOk && s.link.queuedBytes() < QUEUE_HIGH_WATER) break
                                if (System.currentTimeMillis() - o.lastProgressAt > STALL_MS) throw XferError(ConnectionHub.app.getString(com.shazan.airbridge.R.string.xf_stopped, peerName))
                                o.lock.wait(if (windowOk) 10 else 200)
                            }
                        }
                        if (!s.sendBinary(Protocol.chunkFrame(id, i, off, buf, n))) throw XferError("connection lost")
                        off += n
                        sent += n
                        o.pace.sent(sent, System.nanoTime() / 1e9)
                        ui(i, f.name)
                    }
                }
            }
            if (!s.send(Protocol.msg("xfer_done").put("id", id))) throw XferError("connection lost")
            val complete = synchronized(o.lock) {
                while (o.complete == null) {
                    checkAlive(o)
                    if (System.currentTimeMillis() - o.lastProgressAt > 60_000) throw XferError(ConnectionHub.app.getString(com.shazan.airbridge.R.string.xf_no_confirm, peerName))
                    o.lock.wait(500)
                }
                o.complete!!
            }
            if (!complete.optBoolean("ok", true)) throw XferError(ConnectionHub.app.getString(com.shazan.airbridge.R.string.xf_cant_save, peerName))
            val label = if (srcs.size == 1) srcs[0].name else ConnectionHub.app.resources.getQuantityString(com.shazan.airbridge.R.plurals.sh_files, srcs.size, srcs.size)
            if (!clip) {
                ConnectionHub.putTransfer(TransferUi(key, false, peerName, label, srcs.size, srcs.size, total, total, 0, result = ConnectionHub.app.getString(com.shazan.airbridge.R.string.xfer_sent)))
                resultNotification(notifId, ConnectionHub.app.getString(com.shazan.airbridge.R.string.sh_sent_to, peerName),
                    TransferNotifs.summary(ctx, label, total, System.currentTimeMillis() - sendStart), null)
            }
        } catch (e: Exception) {
            val why = when (e) {
                is XferError -> e.message ?: ConnectionHub.app.getString(com.shazan.airbridge.R.string.xf_failed_word)
                is IOException, is SecurityException -> ConnectionHub.app.getString(com.shazan.airbridge.R.string.xf_cant_read, e.message ?: "")
                else -> { Log.e(TAG, "send failed", e); ConnectionHub.app.getString(com.shazan.airbridge.R.string.xf_failed_word) }
            }
            Log.w(TAG, "send $id to $peerName failed: $why")
            val cancelledBy = synchronized(o.lock) { o.cancelled }
            if (cancelledBy == null && !s.isClosed) s.send(cancelMsg(id, "out", "error"))
            val text = if (cancelledBy == "user") ConnectionHub.app.getString(com.shazan.airbridge.R.string.xfer_cancelled) else ConnectionHub.app.getString(com.shazan.airbridge.R.string.xf_failed_detail, why)
            if (!clip) {
                ConnectionHub.putTransfer(TransferUi(key, false, peerName, srcs.firstOrNull()?.name ?: "", 0, srcs.size, 0, 0, 0, result = text))
                resultNotification(notifId, ConnectionHub.app.getString(com.shazan.airbridge.R.string.xf_send_failed, peerName), text, null)
            }
        } finally {
            outgoing.remove(id)
            TransferLocks.release()
            srcs.forEach { it.tmp?.delete() }
        }
    }

    private fun checkAlive(o: Outgoing) {
        o.cancelled?.let {
            throw XferError(when (it) { "user" -> "cancelled"; "error" -> "$peerName couldn't save the files"; else -> "cancelled ($it)" })
        }
        if (s.isClosed) throw XferError(ConnectionHub.app.getString(com.shazan.airbridge.R.string.st_disconnected))
    }

    private fun describe(uri: Uri): Src {
        val cr = ctx.contentResolver
        var name: String? = null
        var size = -1L
        if (uri.scheme == ContentResolver.SCHEME_FILE) {
            uri.path?.let { File(it) }?.let { name = it.name; size = it.length() }
        } else try {
            cr.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)?.use { c ->
                if (c.moveToFirst()) {
                    if (!c.isNull(0)) name = c.getString(0)
                    if (!c.isNull(1)) size = c.getLong(1)
                }
            }
        } catch (e: Exception) { Log.d(TAG, "query $uri: ${e.message}") }
        if (size < 0) size = try { cr.openAssetFileDescriptor(uri, "r")?.use { it.length } ?: -1 } catch (_: Exception) { -1 }
        val finalName = name?.takeIf { it.isNotBlank() } ?: uri.lastPathSegment?.substringAfterLast('/') ?: "file"
        val mime = cr.getType(uri)
        if (size >= 0) return Src(uri, null, finalName, size, mime)
        // Unknown length (some providers stream): spool to cache so the offer has an exact size.
        val tmp = File.createTempFile("send", ".tmp", ctx.cacheDir)
        (cr.openInputStream(uri) ?: throw IOException("cannot open")).use { i -> FileOutputStream(tmp).use { i.copyTo(it) } }
        return Src(uri, tmp, finalName, tmp.length(), mime)
    }

    private fun openSrc(f: Src): InputStream =
        f.tmp?.inputStream() ?: ctx.contentResolver.openInputStream(f.uri) ?: throw IOException("cannot open ${f.name}")

    private fun readFully(input: InputStream, buf: ByteArray, want: Int): Int {
        var got = 0
        while (got < want) {
            val r = input.read(buf, got, want - got)
            if (r < 0) break
            got += r
        }
        return got
    }

    // ================= receiving =================

    private class Meta(val name: String, val size: Long, val mime: String?)

    private fun onOffer(id: Int, m: JSONObject) {
        val isClip = m.optBoolean("clip", false)
        if (isClip && s.peerId?.let { PairStore.isClipboardOff(it) } == true) {
            s.send(Protocol.withReason("xfer_reject", "disabled").put("id", id))
            return
        }
        if (incoming.containsKey(id)) {
            s.send(Protocol.withReason("xfer_reject", "busy").put("id", id)); return
        }
        val metas = ArrayList<Meta>()
        val arr = m.optJSONArray("files")
        for (k in 0 until (arr?.length() ?: 0)) {
            val f = arr?.optJSONObject(k)
            val size = f?.optLong("size", -1) ?: -1
            if (f == null || size < 0) { metas.clear(); break }
            metas.add(Meta(f.str("name") ?: "file", size, f.str("mime")))
        }
        if (metas.isEmpty()) {
            s.send(Protocol.withReason("xfer_reject", "user").put("id", id)); return
        }
        val total = metas.sumOf { it.size }
        val free = try { StatFs(Environment.getExternalStorageDirectory().path).availableBytes } catch (_: Exception) { Long.MAX_VALUE }
        if (total > free - 64L * 1024 * 1024) {
            s.send(Protocol.withReason("xfer_reject", "disk").put("id", id))
            ConnectionHub.toast(ConnectionHub.app.getString(com.shazan.airbridge.R.string.xf_no_space_in, peerName))
            return
        }
        val inc = Incoming(id, metas, total, isClip) // 5.1: a clipboard transfer
        incoming[id] = inc
        TransferLocks.acquire(ctx)
        inc.ackEvery = m.optLong("ack", Protocol.ACK_EVERY / 2).coerceIn(64L * 1024, Protocol.ACK_EVERY / 2)
        s.send(Protocol.msg("xfer_accept").put("id", id).put("window", Protocol.RECV_WINDOW).put("ack", inc.ackEvery))
        Thread(inc, "airbridge-xfer-write-$id").apply { isDaemon = true }.start()
    }

    private inner class Incoming(val id: Int, val files: List<Meta>, val total: Long, val clip: Boolean = false) : Runnable {
        // Bounded by bytes, never blocking the network reader: acks are sent after writing, so a sender
        // that respects the window can never have more than RECV_WINDOW bytes queued here.
        private val queue = LinkedBlockingQueue<Any>()
        private val queuedBytes = AtomicLong()
        @Volatile var cancelled: String? = null
        private val key = "${s.peerId}:in:$id"
        /** How much is written between two acks; the sender may ask for small steps (it paces itself by them, §6.1). */
        var ackEvery = Protocol.ACK_EVERY / 2
        val notifId = notifIds.incrementAndGet()
        // reader-thread validation state
        private var rxIndex = 0
        private var rxOffset = 0L
        // writer-thread state
        private var cur = 0
        private var curWritten = 0L
        private var written = 0L
        private var lastAck = 0L
        private var target: Saver.Target? = null
        // Names already in the destination folder, read once per transfer (not once per file) and kept current.
        private val taken: MutableSet<String> by lazy { if (clip) mutableSetOf() else Saver.existingNames(ctx).toMutableSet() }
        /** A clipboard transfer keeps its files in the cache folder and puts them on the clipboard when it is done. */
        private val clipItems = ArrayList<Pair<Uri, String?>>()
        private fun createTarget(f: Meta): Saver.Target =
            if (clip) ClipStore.create(ctx.cacheDir, "in-$id-$started", f.name, taken) else Saver.create(ctx, f.name, f.mime, taken)
        private val saved = ArrayList<String>()
        private val savedFiles = ArrayList<ReceivedFiles.Item>()
        private val started = System.currentTimeMillis()
        private var lastUi = 0L
        // Timing for the log line at the end (where a slow transfer spends its time).
        private val t0 = System.nanoTime()
        private val busy0 = s.rxBusyNs.get()
        private var waitNs = 0L
        private var writeNs = 0L
        private var publishNs = 0L
        private var acks = 0
        private var maxQueued = 0L

        fun enqueue(item: Any) {
            if (cancelled != null) return
            if (item is Protocol.Chunk) {
                val q = queuedBytes.addAndGet(item.len.toLong())
                if (q > maxQueued) maxQueued = q
                if (q > Protocol.RECV_WINDOW + Protocol.CHUNK_SIZE) {
                    Log.w(TAG, "sender exceeded the window")
                    cancel("error", tellPeer = true)
                    return
                }
            }
            queue.offer(item)
        }

        fun onChunk(c: Protocol.Chunk) {
            if (cancelled != null) return
            // Validate on the reader thread: in-order, in-bounds (§6.2).
            while (rxIndex < files.size && rxOffset == files[rxIndex].size) { rxIndex++; rxOffset = 0 }
            if (rxIndex >= files.size || c.fileIndex != rxIndex || c.offset != rxOffset || c.offset + c.len > files[rxIndex].size) {
                Log.w(TAG, "bad chunk ${c.fileIndex}@${c.offset} (expected $rxIndex@$rxOffset)")
                cancel("error", tellPeer = true)
                return
            }
            rxOffset += c.len
            enqueue(c)
        }

        fun cancel(reason: String, tellPeer: Boolean) {
            if (cancelled != null) return
            cancelled = reason
            if (tellPeer) s.send(cancelMsg(id, "in", reason))
            queue.clear()
            queue.offer(CANCEL)
        }

        override fun run() {
            var ok = false
            try {
                advanceZeroSize()
                while (cancelled == null) {
                    val tw = System.nanoTime()
                    val item = queue.poll(1, TimeUnit.SECONDS)
                    waitNs += System.nanoTime() - tw
                    if (item == null) continue
                    when (item) {
                        CANCEL -> break
                        DONE -> {
                            // Ordered channel: every chunk precedes xfer_done, so anything missing now is lost.
                            if (cur < files.size) throw XferError(ConnectionHub.app.getString(com.shazan.airbridge.R.string.xf_ended_early))
                            ok = true
                            finishAll() // §6.1: xfer_complete only after xfer_done with everything written
                            return
                        }
                        is Protocol.Chunk -> { queuedBytes.addAndGet(-item.len.toLong()); write(item) }
                    }
                }
            } catch (e: Exception) {
                Log.w(TAG, "receive $id from $peerName failed: ${e.message}")
                if (cancelled == null) {
                    cancelled = "error"
                    s.send(cancelMsg(id, "in", "error"))
                }
            } finally {
                if (!ok) {
                    target?.let { Saver.discard(ctx, it) } // partial file only; completed ones stay
                    target = null
                    val text = when (cancelled) {
                        "user" -> ConnectionHub.app.getString(com.shazan.airbridge.R.string.xfer_cancelled)
                        "disconnect" -> ConnectionHub.app.getString(com.shazan.airbridge.R.string.xf_interrupted, peerName)
                        null, "error" -> ConnectionHub.app.getString(com.shazan.airbridge.R.string.xfer_failed)
                        else -> ConnectionHub.app.getString(com.shazan.airbridge.R.string.xf_cancelled_by, peerName)
                    }
                    if (!clip) {
                        ConnectionHub.putTransfer(TransferUi(key, true, peerName, files.getOrNull(cur)?.name ?: "", saved.size, files.size, written, total, 0, result = text))
                        resultNotification(notifId, ConnectionHub.app.getString(com.shazan.airbridge.R.string.xf_in_failed, peerName), text, null)
                    }
                }
                logTiming(ok)
                incoming.remove(id)
                TransferLocks.release()
            }
        }

        private fun write(c: Protocol.Chunk) {
            val f = files[cur]
            val t = target ?: createTarget(f).also { target = it }
            val tw = System.nanoTime()
            t.out.write(c.data, c.dataOff, c.len)
            writeNs += System.nanoTime() - tw
            curWritten += c.len
            written += c.len
            if (curWritten == f.size) {
                val tp = System.nanoTime()
                finishFile()
                publishNs += System.nanoTime() - tp
                ack()
                advanceZeroSize()
            } else if (written - lastAck >= ackEvery) ack() // keeps every gap ≤ 1 MiB for chunks ≤ 1 MiB
            ui()
        }

        private fun finishFile() {
            val t = target ?: return
            t.out.close()
            if (clip) {
                saved.add(t.name)
                Saver.shareUri(ctx, t)?.let { clipItems.add(it to Saver.mimeFor(t.name, files[cur].mime)) }
            } else {
                saved.add(Saver.publish(ctx, t))
                Saver.shareUri(ctx, t)?.let { savedFiles.add(ReceivedFiles.Item(it, Saver.mimeFor(t.name, null))); ReceivedList.note(ctx, it, peerName) }
            }
            target = null
            cur++
            curWritten = 0
        }

        /** Zero-size files have no chunks (§6.2): create them as soon as they are next. */
        private fun advanceZeroSize() {
            while (cur < files.size && files[cur].size == 0L) {
                target = createTarget(files[cur])
                finishFile()
            }
        }

        private fun logTiming(ok: Boolean) {
            val secs = (System.nanoTime() - t0) / 1e9
            fun sec(ns: Long) = String.format(Locale.US, "%.2f s", ns / 1e9)
            Log.i(TAG, String.format(Locale.US, "rx %d %s: %.0f MiB in %.2f s = %.1f MiB/s | writer waiting %s, writing %s, " +
                "publishing %s, %d acks, queue max %d KiB | reader busy %s", id, if (ok) "ok" else "failed", written / 1048576.0, secs,
                written / 1048576.0 / secs.coerceAtLeast(0.001), sec(waitNs), sec(writeNs), sec(publishNs), acks, maxQueued / 1024,
                sec(s.rxBusyNs.get() - busy0)))
        }

        private fun ack() {
            acks++
            lastAck = written
            s.send(Protocol.msg("xfer_ack").put("id", id).put("received", written))
        }

        private fun ui(force: Boolean = false) {
            if (clip) return // quiet
            val now = System.currentTimeMillis()
            if (!force && now - lastUi < UI_INTERVAL_MS) return
            lastUi = now
            val bps = if (now > started) written * 1000 / (now - started) else 0
            val name = files.getOrNull(cur)?.name ?: ""
            ConnectionHub.putTransfer(TransferUi(key, true, peerName, name, saved.size, files.size, written, total, bps))
            progressNotification(notifId, true, name, saved.size, files.size, written, total, bps, cancelAction(id, true, name))
        }

        private fun finishAll() {
            s.send(Protocol.msg("xfer_complete").put("id", id).put("ok", true).put("saved", JSONArray(saved)))
            if (clip) {
                ClipStore.purgeOld(ctx.cacheDir)
                ClipboardSync.setMedia(clipItems.toList())
                return
            }
            val label = if (saved.size == 1) saved[0] else ConnectionHub.app.resources.getQuantityString(com.shazan.airbridge.R.plurals.sh_files, saved.size, saved.size)
            val received = ReceivedFiles(savedFiles.toList()).takeIf { it.items.isNotEmpty() }
            ConnectionHub.putTransfer(TransferUi(key, true, peerName, label, saved.size, files.size, total, total, 0,
                result = ConnectionHub.app.getString(com.shazan.airbridge.R.string.xfer_received), received = received))
            val open = received?.pendingIntent(ctx) ?: PendingIntent.getActivity(ctx, 0,
                Intent(DownloadManager.ACTION_VIEW_DOWNLOADS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
            resultNotification(notifId, ConnectionHub.app.getString(com.shazan.airbridge.R.string.xf_received_from, peerName),
                TransferNotifs.summary(ctx, label, total, System.currentTimeMillis() - started), open, detail = "Downloads/${Saver.SUBDIR}")
        }
    }

    // ================= notifications =================

    private fun progressNotification(
        id: Int, incoming: Boolean, file: String, filesDone: Int, filesTotal: Int,
        done: Long, total: Long, bps: Long, action: NotificationCompat.Action,
    ) {
        TransferNotifs.progress(ctx, id, incoming, peerName, file, filesDone, filesTotal, done, total, bps, action)
    }

    private fun resultNotification(id: Int, title: String, text: String, open: PendingIntent?, detail: String? = null) =
        TransferNotifs.finished(ctx, id, title, text, open, detail)
}

fun formatSpeed(bps: Long): String = String.format(Locale.US, "%.1f MB/s", bps / (1024.0 * 1024.0))

/** Destination handling for received files (§6.3). */
internal object Saver {
    const val SUBDIR = "AirBridge Transfers"
    private const val TAG = "AirBridge.Saver"
    private val RESERVED = setOf("CON", "PRN", "AUX", "NUL") + (1..9).flatMap { listOf("COM$it", "LPT$it") }

    class Target(val out: OutputStream, val uri: Uri?, val file: File?, val name: String)

    fun sanitize(raw: String): String {
        var n = raw.substringAfterLast('/').substringAfterLast('\\')
        n = n.filter { it >= ' ' && it != '\u007f' && it !in '\u0080'..'\u009f' && it !in "<>:\"|?*" }
        n = n.trim('.', ' ')
        if (n.substringBefore('.').trimEnd().uppercase(Locale.ROOT) in RESERVED) n = "_$n"
        n = truncateUtf8(n, 200).trimEnd('.', ' ')
        return n.ifEmpty { "file" }
    }

    private fun truncateUtf8(name: String, maxBytes: Int): String {
        if (name.toByteArray(Charsets.UTF_8).size <= maxBytes) return name
        val dot = name.lastIndexOf('.')
        val ext = if (dot > 0 && name.length - dot <= 16) name.substring(dot) else ""
        var base = name.substring(0, name.length - ext.length)
        while (base.isNotEmpty() && (base + ext).toByteArray(Charsets.UTF_8).size > maxBytes) {
            base = base.substring(0, base.offsetByCodePoints(base.length, -1))
        }
        return base + ext
    }

    private fun unique(name: String, exists: (String) -> Boolean): String {
        if (!exists(name)) return name
        val dot = name.lastIndexOf('.')
        val base = if (dot > 0) name.substring(0, dot) else name
        val ext = if (dot > 0) name.substring(dot) else ""
        for (i in 2..9999) {
            val c = "$base ($i)$ext"
            if (!exists(c)) return c
        }
        return "$base (${System.currentTimeMillis()})$ext"
    }

    fun mimeFor(name: String, offered: String?): String {
        val ext = name.substringAfterLast('.', "").lowercase(Locale.ROOT)
        return MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext)
            ?: offered?.takeIf { it.contains('/') && ext.isEmpty() }
            ?: "application/octet-stream"
    }

    /** [taken] = names already present in the destination (see [existingNames]); updated with the name chosen. */
    fun create(ctx: Context, rawName: String, offeredMime: String?, taken: MutableSet<String>): Target {
        val clean = sanitize(rawName)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            val cr = ctx.contentResolver
            val name = unique(clean) { it in taken }.also { taken.add(it) }
            val cv = ContentValues().apply {
                put(MediaStore.MediaColumns.DISPLAY_NAME, name)
                put(MediaStore.MediaColumns.MIME_TYPE, mimeFor(name, offeredMime))
                put(MediaStore.MediaColumns.RELATIVE_PATH, "${Environment.DIRECTORY_DOWNLOADS}/$SUBDIR")
                put(MediaStore.MediaColumns.IS_PENDING, 1)
            }
            val uri = cr.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, cv) ?: throw IOException("MediaStore insert failed")
            val out = try { cr.openOutputStream(uri, "w") } catch (e: Exception) { null }
            if (out == null) { cr.delete(uri, null, null); throw IOException("cannot open output") }
            val actual = try {
                cr.query(uri, arrayOf(MediaStore.MediaColumns.DISPLAY_NAME), null, null, null)?.use { c ->
                    if (c.moveToFirst()) c.getString(0) else null
                }
            } catch (_: Exception) { null }
            if (actual != null) taken.add(actual)
            return Target(out.buffered(256 * 1024), uri, null, actual ?: name)
        }
        val granted = ContextCompat.checkSelfPermission(ctx, Manifest.permission.WRITE_EXTERNAL_STORAGE) == PackageManager.PERMISSION_GRANTED
        @Suppress("DEPRECATION")
        val root = if (granted) Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
        else ctx.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS) ?: ctx.filesDir
        val dir = File(root, SUBDIR).apply { mkdirs() }
        val name = unique(clean) { File(dir, it).exists() }
        val f = File(dir, name)
        if (f.canonicalFile.parentFile != dir.canonicalFile) throw IOException("bad path")
        return Target(FileOutputStream(f).buffered(256 * 1024), null, f, name)
    }

    /** A content URI other apps can open the saved file by (MediaStore on Android 10+, our FileProvider before). */
    fun shareUri(ctx: Context, t: Target): Uri? = t.uri ?: t.file?.let { f ->
        try { androidx.core.content.FileProvider.getUriForFile(ctx, "${ctx.packageName}.files", f) }
        catch (e: Exception) { Log.w(TAG, "share uri", e); null }
    }

    /** Makes the file visible; returns its final name. */
    fun publish(ctx: Context, t: Target): String {
        if (t.uri != null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            ctx.contentResolver.update(t.uri, ContentValues().apply { put(MediaStore.MediaColumns.IS_PENDING, 0) }, null, null)
        } else if (t.file != null) {
            MediaScannerConnection.scanFile(ctx, arrayOf(t.file.path), null, null)
        }
        return t.name
    }

    fun discard(ctx: Context, t: Target) {
        try { t.out.close() } catch (_: Exception) {}
        try {
            if (t.uri != null) ctx.contentResolver.delete(t.uri, null, null)
            t.file?.delete()
        } catch (e: Exception) { Log.w(TAG, "discard", e) }
    }

    fun existingNames(ctx: Context): Set<String> {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return emptySet()
        val out = HashSet<String>()
        try {
            ctx.contentResolver.query(
                MediaStore.Downloads.EXTERNAL_CONTENT_URI, arrayOf(MediaStore.MediaColumns.DISPLAY_NAME),
                "${MediaStore.MediaColumns.RELATIVE_PATH} LIKE ?", arrayOf("${Environment.DIRECTORY_DOWNLOADS}/$SUBDIR%"), null,
            )?.use { c -> while (c.moveToNext()) c.getString(0)?.let { out.add(it) } }
        } catch (e: Exception) { Log.d(TAG, "existingNames: ${e.message}") }
        return out
    }

    /** Delete IS_PENDING rows left by a crash/kill mid-transfer. Call before any transfer starts. */
    fun cleanupStalePending(ctx: Context) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return
        try {
            val cr = ctx.contentResolver
            val sel = "${MediaStore.MediaColumns.RELATIVE_PATH} LIKE ? AND ${MediaStore.MediaColumns.IS_PENDING}=1"
            val args = arrayOf("${Environment.DIRECTORY_DOWNLOADS}/$SUBDIR%")
            val cursor = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                cr.query(MediaStore.Downloads.EXTERNAL_CONTENT_URI, arrayOf(MediaStore.MediaColumns._ID), Bundle().apply {
                    putInt(MediaStore.QUERY_ARG_MATCH_PENDING, MediaStore.MATCH_ONLY)
                    putString(ContentResolver.QUERY_ARG_SQL_SELECTION, "${MediaStore.MediaColumns.RELATIVE_PATH} LIKE ?")
                    putStringArray(ContentResolver.QUERY_ARG_SQL_SELECTION_ARGS, args)
                }, null)
            } else {
                @Suppress("DEPRECATION")
                cr.query(MediaStore.setIncludePending(MediaStore.Downloads.EXTERNAL_CONTENT_URI), arrayOf(MediaStore.MediaColumns._ID), sel, args, null)
            }
            cursor?.use { c ->
                while (c.moveToNext()) {
                    cr.delete(ContentUris.withAppendedId(MediaStore.Downloads.EXTERNAL_CONTENT_URI, c.getLong(0)), null, null)
                }
            }
        } catch (e: Exception) { Log.w(TAG, "cleanupStalePending", e) }
    }
}
