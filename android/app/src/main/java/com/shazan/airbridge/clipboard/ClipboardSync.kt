package com.shazan.airbridge.clipboard

import android.app.Activity
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.res.Resources
import android.net.Uri
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityNodeInfo
import com.shazan.airbridge.BuildConfig
import com.shazan.airbridge.connection.ConnectionHub
import com.shazan.airbridge.connection.pairing.PairStore
import com.shazan.airbridge.connection.session.Protocol
import com.shazan.airbridge.connection.session.Session
import com.shazan.airbridge.connection.session.str
import org.json.JSONObject
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/**
 * Clipboard sync (§5).
 *
 * Android 10+ only lets the focused app (or the default keyboard) read the clipboard - and, in stock
 * AOSP, even the change listener and the clip description are withheld from background apps. Outgoing
 * pushes therefore happen when:
 *  - the clipboard changes while the service runs and automatic sync is on → [onChangeSignal]: debounced,
 *    then read by briefly taking focus ([ClipFocusWindow], else the invisible [SyncActivity]). Signals come
 *    from the change listener (fires in the background on some ROMs, and whenever we are focused) and from
 *    the optional "AirBridge Typing & Clipboard" accessibility service when the user enabled it
 *    ([onAccessibilityEvent]; without it the bubble / tile / focus paths below remain). If the focused read is
 *    blocked, the copy is marked [pending] and the bubble shows a dot.
 *  - the user pushes (tile / bubble / share / notification) → [pushNow] or [pushText], always sent
 *  - a controller asked for `copy`              → the input half calls `ClipboardSync.pushNow("copy")`
 *  - our app gains focus with changed content   → [onAppFocused]
 *
 * Automatic sends never include content flagged sensitive or what we just received. An image or files on the clipboard
 * go to peers with `clip_media` as a clipboard transfer (docs/protocol.md 5.1), within the limits of [ClipMedia].
 * Logs carry only lengths and short hashes, never clipboard text.
 */
object ClipboardSync {
    private const val TAG = "AirBridge.Clip"
    const val EXTRA_REASON = "reason"
    /** Settings switch "Send copies to my computers automatically" (default on). */
    const val PREF_AUTO = "CLIP_AUTO_SEND"
    private const val PREF_AUTO_FROM_SERVICE = "CLIP_AUTO_FROM_SERVICE"
    /** How long after a tap on Copy the clipboard is looked at again when nothing new was on it. */
    private const val AGAIN_MS = 900L
    /** Label of clips AirBridge sets itself (own-change suppression). */
    private const val OWN_LABEL = "AirBridge"
    // Same strings as ClipDescription.EXTRA_IS_SENSITIVE / EXTRA_IS_REMOTE_DEVICE (API 33), which apps
    // set on older releases too.
    private const val EXTRA_IS_SENSITIVE = "android.content.extra.IS_SENSITIVE"
    private const val EXTRA_IS_REMOTE_DEVICE = "android.content.extra.IS_REMOTE_DEVICE"
    /** How long the overlay focus window may take before we fall back to [SyncActivity]. */
    private const val WINDOW_FOCUS_TIMEOUT_MS = 1_000L
    private const val SYSTEM_UI = "com.android.systemui"

    /** Reasons for which the user explicitly asked to push (send even if unchanged, show feedback). */
    private val FORCED = setOf("tile", "bubble", "share", "manual")

    private val cm: ClipboardManager by lazy { ConnectionHub.app.getSystemService(ClipboardManager::class.java) }
    private val prefs by lazy { ConnectionHub.app.getSharedPreferences("AirBridgePrefs", Context.MODE_PRIVATE) }

    /** Main thread only. */
    private val policy = ClipAutoPolicy()
    private var focusWindow: ClipFocusWindow? = null
    /** Bumped whenever a focused read completes or a new one starts; stale timeouts compare against it. */
    private var readToken = 0
    private var listening = false

    private val _pending = MutableStateFlow(false)
    /** The latest copy could not be sent automatically; tapping the bubble sends it. */
    val pending: StateFlow<Boolean> = _pending

    private val listener = ClipboardManager.OnPrimaryClipChangedListener { onChangeSignal("listener") }
    private val timer = Runnable { onTimer() }
    /** Phones that copy a screenshot say nothing about it: see [PictureWatch]. */
    private val pictures by lazy {
        PictureWatch(ConnectionHub.app, ConnectionHub.main,
            onSaved = { if (autoEnabled) Screenshots.look() },
            // With the folder known there is no need to look at the clipboard as well (it would send the same picture twice).
            onPicture = { if (autoEnabled && !Screenshots.on) { again = 2; onChangeSignal("picture") } })
    }

    fun startListening() = ConnectionHub.main.post {
        if (!listening) { cm.addPrimaryClipChangedListener(listener); listening = true }
        pictures.start()
    }

    fun stopListening() = ConnectionHub.main.post {
        if (listening) { cm.removePrimaryClipChangedListener(listener); listening = false }
        pictures.stop()
        ConnectionHub.main.removeCallbacks(timer)
        readToken++ // a focused read still waiting for focus gives up quietly
        again = 0
        policy.reset(); syncPending()
        focusWindow?.hide()
    }

    var autoEnabled: Boolean
        get() = prefs.getBoolean(PREF_AUTO, true)
        set(on) { prefs.edit().putBoolean(PREF_AUTO, on).apply() }

    // ---------------------------------------------------------------- automatic push

    /**
     * Something suggests the clipboard changed ([source] is only logged). Debounced; reads the clipboard
     * (taking focus if needed) and sends it to every ready peer with `clip`. Any thread.
     */
    fun onChangeSignal(source: String) {
        if (Looper.myLooper() != Looper.getMainLooper()) { ConnectionHub.main.post { onChangeSignal(source) }; return }
        val meta = describe()
        val d = policy.onChange(now(), meta, autoEnabled, hasClipPeers())
        syncPending()
        Log.d(TAG, "change ($source, description ${if (meta == null) "hidden" else "readable"}): $d")
        if (d is ClipAutoPolicy.Decision.Wait) ConnectionHub.main.postDelayed(timer, d.delayMs)
    }

    private fun onTimer() {
        when (val d = policy.onTimer(now(), autoEnabled, hasClipPeers())) {
            is ClipAutoPolicy.Decision.Wait -> ConnectionHub.main.postDelayed(timer, d.delayMs)
            ClipAutoPolicy.Decision.Read -> {
                // A direct read works while we are focused, and on ROMs that let background apps read.
                val clip = readClip()
                if (clip != null) onFocusedRead(clip, "auto") else autoPush()
            }
            else -> Log.d(TAG, "auto: $d")
        }
    }

    /** Take focus for a moment to read and send the clipboard (reason `"auto"`). */
    internal fun autoPush() = focusedRead("auto")

    /**
     * Accessibility events that mean "the user just copied", as Android doesn't tell a background app: its clipboard
     * preview appearing (Android 13+), a tap on something called Copy or Cut, or the "Copied" message afterwards (both
     * [CopySignals], for phones without that preview). Labels only; nothing is kept. Cheap; called for every event. Main thread.
     */
    fun onAccessibilityEvent(e: AccessibilityEvent) {
        val pkg = e.packageName?.toString() ?: return
        if (pkg == ConnectionHub.app.packageName || !autoEnabled) return
        val why = when (e.eventType) {
            AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED -> if (pkg == SYSTEM_UI && !(BuildConfig.DEBUG && prefs.getBoolean("DEBUG_NO_CLIP_PREVIEW", false)) && isClipboardOverlay(e)) "preview" else null
            AccessibilityEvent.TYPE_VIEW_CLICKED -> if (isCopyButton(e)) "button" else null
            // Toasts; a real notification that mentions the clipboard is not a copy.
            AccessibilityEvent.TYPE_NOTIFICATION_STATE_CHANGED ->
                if (e.parcelableData == null && e.text.any { CopySignals.isMessage(it) }) "message" else null
            else -> null
        } ?: return
        if (why == "button") again = 1 // the app may still be busy putting it on the clipboard
        onChangeSignal(why)
    }

    private fun isCopyButton(e: AccessibilityEvent): Boolean {
        val words = listOf(copyLabel, cutLabel)
        if (e.text.any { CopySignals.isButton(it, null, words) } || CopySignals.isButton(e.contentDescription, null, words)) return true
        // Some apps (Chrome) name the button only on the button itself; an icon says it in its id or in the picture inside it.
        val node = try { e.source } catch (_: Exception) { null } ?: return false
        return CopySignals.isButton(node.text, node.viewIdResourceName, words) || CopySignals.isButton(node.contentDescription, null, words) ||
            (0 until minOf(node.childCount, 4)).any { i -> node.getChild(i)?.let { CopySignals.isButton(it.contentDescription ?: it.text, it.viewIdResourceName, words) } == true }
    }

    /** After a tap on Copy or a screenshot: how often to look once more if the clipboard still held the old content. */
    private var again = 0

    /** The "Typing & clipboard" service was switched on: that is asking for copies to go by themselves (once; the switch stays the user's). */
    fun onTypingServiceOn() {
        if (prefs.getBoolean(PREF_AUTO_FROM_SERVICE, false)) return
        prefs.edit().putBoolean(PREF_AUTO_FROM_SERVICE, true).putBoolean(PREF_AUTO, true).apply()
    }

    /**
     * AOSP `clipboard_overlay.xml`: the root `clipboard_ui` carries `@string/clipboard_overlay_window_name`.
     * The overlay is not the active window: [AccessibilityEvent.getSource] needs the text service's
     * flagRetrieveInteractiveWindows. The event's own description/text is checked first in case a ROM fills it.
     */
    private fun isClipboardOverlay(e: AccessibilityEvent): Boolean {
        if (matchesOverlay(e.contentDescription) || e.text.any { matchesOverlay(it) }) return true
        return try {
            val root = e.source ?: return false
            isOverlayNode(root) || (0 until minOf(root.childCount, 3)).any { i -> root.getChild(i)?.let { isOverlayNode(it) } == true }
        } catch (_: Exception) { false }
    }

    private fun isOverlayNode(n: AccessibilityNodeInfo) = matchesOverlay(n.contentDescription)

    private fun matchesOverlay(s: CharSequence?) = s?.toString()?.trim()?.equals(overlayName, ignoreCase = true) == true

    private val overlayName by lazy {
        try {
            val res = ConnectionHub.app.packageManager.getResourcesForApplication(SYSTEM_UI)
            res.getString(res.getIdentifier("clipboard_overlay_window_name", "string", SYSTEM_UI))
        } catch (_: Exception) { "Clipboard" }
    }
    private val copyLabel by lazy { Resources.getSystem().getString(android.R.string.copy) }
    private val cutLabel by lazy { Resources.getSystem().getString(android.R.string.cut) }

    /** E.g. the service was restarted by the system: copies made meanwhile were missed. */
    fun markPending(why: String) = ConnectionHub.main.post {
        policy.markPending(); syncPending()
        Log.i(TAG, "pending ($why)")
    }

    // ---------------------------------------------------------------- user-triggered push

    /**
     * Push the current clipboard to every connected peer. For `reason == "copy"` the read is
     * delayed slightly so the target app has finished writing the clipboard. Any thread.
     */
    @JvmStatic
    fun pushNow(reason: String = "manual") {
        val delay = if (reason == "copy") 300L else 0L
        ConnectionHub.main.postDelayed({ focusedRead(reason) }, delay)
    }

    /**
     * Read the clipboard with focus: overlay focus window first (no background-activity-start rules
     * apply), then [SyncActivity], then give up - marking the copy [pending] (and telling the user if
     * they asked for it). Main thread.
     */
    private fun focusedRead(reason: String) {
        val token = ++readToken
        val window = focusWindow ?: ClipFocusWindow(ConnectionHub.app).also { focusWindow = it }
        if (window.show { onFocusedRead(readClip(), reason) }) {
            Log.d(TAG, "$reason: focused read via window")
            ConnectionHub.main.postDelayed({
                if (token != readToken) return@postDelayed
                window.hide()
                Log.i(TAG, "$reason: window got no focus in ${WINDOW_FOCUS_TIMEOUT_MS}ms, trying activity")
                startSyncActivity(reason, token)
            }, WINDOW_FOCUS_TIMEOUT_MS)
        } else {
            startSyncActivity(reason, token)
        }
    }

    private fun startSyncActivity(reason: String, token: Int) {
        try {
            ConnectionHub.app.startActivity(
                Intent(ConnectionHub.app, SyncActivity::class.java)
                    .putExtra(EXTRA_REASON, reason)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_NO_ANIMATION or Intent.FLAG_ACTIVITY_EXCLUDE_FROM_RECENTS)
            )
            Log.d(TAG, "$reason: focused read via activity")
        } catch (e: Exception) {
            // Blocked background starts are usually silent (no exception); the timeout below covers both.
            Log.w(TAG, "$reason: cannot start SyncActivity: ${e.javaClass.simpleName}")
        }
        ConnectionHub.main.postDelayed({
            if (token != readToken) return@postDelayed
            readToken++
            focusWindow?.hide()
            if (reason == "auto") policy.onReadFailed() else policy.markPending()
            syncPending()
            Log.i(TAG, "$reason: focused read blocked → pending (tap the bubble to send)")
            if (reason in FORCED) ConnectionHub.toast(ConnectionHub.app.getString(com.shazan.airbridge.R.string.cs_cant_read))
        }, policy.readTimeoutMs - WINDOW_FOCUS_TIMEOUT_MS)
    }

    /** One of our windows has focus and read [clip] (null = empty/unreadable). Main thread. */
    fun onFocusedRead(clip: ClipData?, reason: String) {
        readToken++ // cancels the pending timeouts
        val text = clip?.let { textOf(it) }
        val media = if (text == null && clip != null) mediaOf(clip) else null
        if (reason == "auto") {
            if (media != null && clip != null) { pushMedia(media, clip, "auto"); return }
            val bytes = text?.toByteArray(Charsets.UTF_8)?.size ?: 0
            val hash = text?.let { Protocol.sha256Hex(it) }
            val d = policy.onRead(clip?.let { metaOf(it.description, it) }, hash, bytes, Protocol.MAX_CLIP_BYTES)
            syncPending()
            Log.i(TAG, "auto: read len=${text?.length ?: 0} hash=${hash?.take(8)} → $d")
            if (d == ClipAutoPolicy.Decision.Send && text != null) { again = 0; pushText(text, "auto") }
            else lookAgain(d)
            return
        }
        when {
            text != null -> pushText(text, reason)
            media != null && clip != null -> pushMedia(media, clip, reason)
            reason != "copy" -> { policy.clearPending(); syncPending(); ConnectionHub.toast(ConnectionHub.app.getString(com.shazan.airbridge.R.string.cs_no_text)) }
        }
    }

    /** Nothing new was there: the app or the phone may still be busy putting it on the clipboard. */
    private fun lookAgain(d: ClipAutoPolicy.Decision) {
        if (again <= 0 || d !is ClipAutoPolicy.Decision.Skipped) return
        if (d.why !in setOf(ClipAutoPolicy.Skip.UNCHANGED, ClipAutoPolicy.Skip.ECHO, ClipAutoPolicy.Skip.EMPTY, ClipAutoPolicy.Skip.OWN_CLIP)) return
        again--
        ConnectionHub.main.postDelayed({ onChangeSignal("again") }, AGAIN_MS)
    }

    /** Our activity just got focus: send if the clipboard changed since we last saw it (automatic). */
    fun onAppFocused(activity: Activity) {
        if (!activity.hasWindowFocus() || !autoEnabled) return
        val clip = readClip() ?: return
        val text = textOf(clip)
        if (text == null) {
            val media = mediaOf(clip) ?: return
            if (policy.checkMedia(metaOf(clip.description, clip), mediaHash(media, clip)) == null) pushMedia(media, clip, "foreground")
            return
        }
        val hash = text.let { Protocol.sha256Hex(it) }
        val skip = policy.check(metaOf(clip.description, clip), hash, text?.toByteArray(Charsets.UTF_8)?.size ?: 0, Protocol.MAX_CLIP_BYTES)
        if (skip == null && text != null) pushText(text, "foreground")
    }

    // ---------------------------------------------------------------- reading

    /** Read the clipboard as text; only works while one of our windows has focus. */
    fun readText(): String? = readClip()?.let { textOf(it) }

    /** The raw clip; only readable while one of our windows has focus. */
    fun readClip(): ClipData? = try {
        cm.primaryClip?.takeIf { it.itemCount > 0 }
    } catch (e: Exception) { null }

    private fun textOf(clip: ClipData): String? = try {
        val item = clip.getItemAt(0)
        if (isFileList(clip.description, item)) null
        else item.coerceToText(ConnectionHub.app)?.toString()?.takeIf { it.isNotEmpty() }
    } catch (e: Exception) { null }

    /** The content URIs of a clip that holds an image or files and no text, or null. */
    private fun mediaOf(clip: ClipData): List<Uri>? {
        if (!isFileList(clip.description, clip.getItemAt(0))) return null
        return (0 until clip.itemCount).mapNotNull { i -> clip.getItemAt(i).uri?.takeIf { it.scheme == "content" } }.takeIf { it.isNotEmpty() }
    }

    private fun mediaHash(uris: List<Uri>, clip: ClipData) =
        // With the time of the copy: a phone may keep its latest screenshot under one fixed address.
        Protocol.sha256Hex(uris.joinToString("|") + "|" + (clip.description.takeIf { it.mimeTypeCount > 0 }?.getMimeType(0) ?: "") + "|" + clip.description.timestamp)

    /** The clip description, if readable (null in the background on stock Android). */
    private fun describe(): ClipMeta? = try {
        cm.primaryClipDescription?.let { metaOf(it, null) }
    } catch (e: Exception) { null }

    private fun metaOf(desc: ClipDescription?, clip: ClipData?): ClipMeta? {
        desc ?: return null
        val extras = desc.extras
        val item = clip?.takeIf { it.itemCount > 0 }?.getItemAt(0)
        return ClipMeta(
            sensitive = extras?.getBoolean(EXTRA_IS_SENSITIVE, false) == true,
            remoteDevice = extras?.getBoolean(EXTRA_IS_REMOTE_DEVICE, false) == true,
            fileList = if (item != null) isFileList(desc, item)
                else desc.hasMimeType(ClipDescription.MIMETYPE_TEXT_URILIST) && !desc.hasMimeType("text/plain"),
            ownClip = desc.label?.toString() == OWN_LABEL,
        )
    }

    private fun isFileList(desc: ClipDescription?, item: ClipData.Item): Boolean {
        val uri = item.uri ?: return false
        return (desc?.hasMimeType(ClipDescription.MIMETYPE_TEXT_URILIST) == true || item.text == null) &&
            (uri.scheme == "content" || uri.scheme == "file")
    }

    // ---------------------------------------------------------------- sending

    /**
     * Send [text] to all ready peers with `clip`. Unless forced, skips content that we just
     * received (echo suppression) or already sent. Main thread.
     * @return number of peers it was sent to.
     */
    fun pushText(text: String, reason: String, force: Boolean = reason in FORCED): Int {
        val hash = Protocol.sha256Hex(text)
        if (!force && policy.isDuplicate(hash)) return 0
        if (text.toByteArray(Charsets.UTF_8).size > Protocol.MAX_CLIP_BYTES) {
            if (force || reason == "copy" || reason == "auto") ConnectionHub.toast(ConnectionHub.app.getString(com.shazan.airbridge.R.string.cs_too_large))
            return 0
        }
        val targets = ConnectionHub.readySessions().filter { "clip" in it.peerCaps && !isClipboardOff(it) }
        if (targets.isEmpty()) {
            if (force) ConnectionHub.toast(ConnectionHub.app.getString(com.shazan.airbridge.R.string.sh_no_devices))
            return 0
        }
        val msg = Protocol.clip(text)
        val n = targets.count { it.send(msg) }
        if (n > 0) { policy.onPushed(hash); syncPending() }
        Log.i(TAG, "sent ($reason) len=${text.length} hash=${hash.take(8)} to $n peer(s)")
        if (force) ConnectionHub.toast(if (n == 1) ConnectionHub.app.getString(com.shazan.airbridge.R.string.cs_copied_to, targets.first().peerName) else ConnectionHub.app.resources.getQuantityString(com.shazan.airbridge.R.plurals.cs_copied_n, n, n))
        return n
    }

    /**
     * Send the image or files in [clip] to every ready peer with `clip_media`, as a clipboard transfer (docs/protocol.md
     * 5.1). The content URIs stay readable because this runs while we hold focus. Main thread.
     * @return number of peers it was sent to.
     */
    private fun pushMedia(uris: List<Uri>, clip: ClipData, reason: String): Int {
        val force = reason in FORCED
        val hash = mediaHash(uris, clip)
        if (reason == "auto") {
            val d = policy.onReadMedia(metaOf(clip.description, clip), hash)
            syncPending()
            Log.i(TAG, "auto: media ${uris.size} item(s) hash=${hash.take(8)} → $d")
            if (d != ClipAutoPolicy.Decision.Send) { lookAgain(d); return 0 }
            again = 0
        } else if (!force && policy.isDuplicate(hash)) return 0
        val targets = ConnectionHub.readySessions().filter { "clip_media" in it.peerCaps && !isClipboardOff(it) }
        if (targets.isEmpty()) {
            if (force) ConnectionHub.toast(ConnectionHub.app.getString(com.shazan.airbridge.R.string.sh_no_devices))
            return 0
        }
        targets.forEach { it.xfer.send(uris, clip = true) }
        policy.onPushed(hash); syncPending()
        Log.i(TAG, "sent media ($reason) ${uris.size} item(s) hash=${hash.take(8)} to ${targets.size} peer(s)")
        return targets.size
    }

    /**
     * A clipboard transfer from another device finished (docs/protocol.md 5.1): put its image or files on this phone's
     * clipboard. Labelled as our own so it is not sent straight back. Any thread.
     */
    fun setMedia(items: List<Pair<Uri, String?>>) {
        if (items.isEmpty()) return
        ConnectionHub.main.post {
            policy.onRemoteSet(now(), Protocol.sha256Hex(items.joinToString("|") { it.first.toString() }))
            try {
                val clip = ClipData(OWN_LABEL, arrayOf(items[0].second ?: "application/octet-stream"), ClipData.Item(items[0].first))
                for (i in 1 until items.size) clip.addItem(ConnectionHub.app.contentResolver, ClipData.Item(items[i].first))
                cm.setPrimaryClip(clip)
            } catch (e: Exception) { Log.w(TAG, "setPrimaryClip (media)", e) }
        }
    }

    /** Share sheet: send text to one peer. */
    fun sendTextTo(peerId: String, text: String): Boolean {
        if (text.toByteArray(Charsets.UTF_8).size > Protocol.MAX_CLIP_BYTES) {
            ConnectionHub.toast(ConnectionHub.app.getString(com.shazan.airbridge.R.string.cs_text_too_large)); return false
        }
        return ConnectionHub.readySession(peerId)?.send(Protocol.clip(text)) ?: false
    }

    fun onRemote(s: Session, m: JSONObject) {
        if (isClipboardOff(s)) return
        if (m.str("kind") != "text") return // "image" reserved
        val text = m.str("text") ?: return
        if (text.toByteArray(Charsets.UTF_8).size > Protocol.MAX_CLIP_BYTES) return
        val hash = Protocol.sha256Hex(text)
        ConnectionHub.main.post {
            // The same text again (just received, or what this phone sent itself): setting it again would only
            // flash Android's "copied" popup and could feed a ping-pong between devices.
            if (hash == policy.lastRemoteHash || hash == policy.lastSentHash) { Log.d(TAG, "remote: same text, not set again"); return@post }
            policy.onRemoteSet(now(), hash)
            try { cm.setPrimaryClip(ClipData.newPlainText(OWN_LABEL, text)) }
            catch (e: Exception) { Log.w(TAG, "setPrimaryClip", e) }
        }
    }

    private fun isClipboardOff(s: Session) = s.peerId?.let { PairStore.isClipboardOff(it) } == true
    private fun hasClipPeers() = ConnectionHub.readySessions().any { "clip" in it.peerCaps && !isClipboardOff(it) }
    private fun syncPending() { _pending.value = policy.pending }
    private fun now() = SystemClock.elapsedRealtime()
}
