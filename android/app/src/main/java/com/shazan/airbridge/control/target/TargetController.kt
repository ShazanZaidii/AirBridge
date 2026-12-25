package com.shazan.airbridge.control.target

import com.shazan.airbridge.control.accessibility.TypingAccessibilityService
import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.AccessibilityServiceInfo
import android.accessibilityservice.GestureDescription
import android.graphics.Path
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import com.shazan.airbridge.connection.PeerBus
import com.shazan.airbridge.connection.PeerInfo
import com.shazan.airbridge.control.ControlLease
import com.shazan.airbridge.control.InputRouter
import com.shazan.airbridge.control.NetHooks
import com.shazan.airbridge.phone.unlock.PhoneUnlock
import org.json.JSONObject
import kotlin.math.abs
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.min

/**
 * Target role (protocol.md §8): a controller's pointer/keyboard drives this phone through the
 * accessibility service. Entry points may be called from any thread; all work runs on main.
 */
class TargetController(internal val service: AccessibilityService) {

    companion object {
        /** When a scroll message arrived ([onControl]), stamped into it. */
        private const val RX = "_rx"
        private const val TAG = "AirBridgeTarget"
        const val GAIN = 1.6f // owner-tuned feel
        const val CAP_KEYBOARDS = "kb_guest"
        /** Esc and Enter put the guide away. */
        private val GUIDE_KEYS = setOf(com.shazan.airbridge.control.keyboard.Hid.ESC, com.shazan.airbridge.control.keyboard.Hid.ENTER)
        private const val LEAVE_PX = 20f
        private const val HOLD_START_MS = 150L // finger goes down for real after this (long-press ≈ 550 ms)
        /** On the gesture bar a finger resting still is Android's long-press (Circle to Search / Lens): with a mouse
         *  people pause before they swipe, so there the finger only goes down when the pointer moves, or after this
         *  long, for a long-press meant as one (#30). */
        private const val GESTURE_BAR_HOLD_MS = 1000L
        private const val GESTURE_BAR_DP = 48f
        private const val SEGMENT_MS = 12L
        private const val DIRECT_IDLE_HIDE_MS = 10_000L
        private const val DOUBLE_TAP_WINDOW_MS = 500L
        /** dp of finger per point of two-finger scrolling. */
        private const val SCROLL_GAIN = 0.95f
        /** Two fingers swiping down with the cursor this close to the top open the shade, as a finger from the top does. */
        private const val SHADE_ZONE_DP = 32f
        private const val SHADE_PULL_DP = 24f
        /** A second pull this soon after the first opens Quick Settings, as a second swipe down does. */
        private const val SHADE_AGAIN_MS = 8_000L
        private const val SILENCE_CHECK_MS = 2_000L
        /** After a hand-back the cursor keeps following in-flight moves while it fades. */
        private const val FADE_FOLLOW_MS = 160L
    }

    internal val main = Handler(Looper.getMainLooper())
    private val density = service.resources.displayMetrics.density
    private val cursor = VirtualCursor(service)
    internal val keys = TargetKeys(this)
    internal val actions = SystemActions(this)

    /** Logical (unsmoothed) pointer position in display pixels. */
    internal var x = 0f; private set
    internal var y = 0f; private set
    internal val screenW get() = cursor.screenW
    internal val screenH get() = cursor.screenH

    private var controllerId: String? = null
    private var entryEdge: String? = null
    private val edgeLeave = EdgeLeave(36f * density)
    /** The other edges, towards the next device: a firmer push than back where it came from. */
    private val edgePass = EdgeLeave(60f * density)
    private var passEdge: String? = null
    private var toldShared = false

    private var btnDown = false
    private var downX = 0f
    private var downY = 0f
    private var drag: DragStroke? = null
    private val holdStart = Runnable { if (btnDown && drag == null) startDrag() }

    private var lastTapAt = 0L
    private var lastTapX = 0f
    private var lastTapY = 0f

    private val idleHide = Runnable { if (controllerId == null) cursor.fadeOut() }

    /** §8.8 carried drag: the ghost that follows our cursor while a controller drags files over. */
    private val carry = DragCarryTarget()

    /** §8.6 lease table: who may drive this phone right now. */
    private val lease = ControlLease()
    private var leaseBubbleOn = false
    private val peerNames = HashMap<String, String>()
    private val leaseExpiry = Runnable { checkLeaseExpiry() }
    private var reportedHolder: String? = null
    private val silenceCheck = object : Runnable {
        override fun run() {
            val h = lease.holder ?: return
            if (lease.isSilent(SystemClock.uptimeMillis(), PeerBus.lastHeard(h))) {
                Log.i(TAG, "no message from lease holder $h for 10 s: releasing")
                dropHolder(h)
            } else main.postDelayed(this, SILENCE_CHECK_MS)
        }
    }
    private val screenOff = object : android.content.BroadcastReceiver() {
        override fun onReceive(c: android.content.Context?, i: android.content.Intent?) {
            if (i?.action == android.content.Intent.ACTION_SCREEN_OFF) main.post { releaseControl("screen off") }
        }
    }
    private var screenOffRegistered = false

    // ---------------------------------------------------------------- lifecycle

    fun start() {
        cursor.attach()
        x = screenW / 2f
        y = screenH / 2f
        try {
            service.registerReceiver(screenOff, android.content.IntentFilter(android.content.Intent.ACTION_SCREEN_OFF))
            screenOffRegistered = true
        } catch (t: Throwable) { Log.w(TAG, "screen-off receiver", t) }
    }

    /** Service stopping (disabled, unbound): hand the cursor back first so the controller isn't stuck. */
    fun stop() {
        val c = controllerId
        if (c != null) try {
            val edge = entryEdge ?: "left"
            PeerBus.send(c, leaveMsg(edge, relAlong(edge)).put("reason", TargetAck.UNAVAILABLE))
        } catch (_: Throwable) {}
        lease.clear()
        controllerId = null
        syncLeaseBubble()
        releaseAll()
        cursor.detach()
        main.removeCallbacksAndMessages(null)
        fin { forget() }
        fingerH.removeCallbacksAndMessages(null)
        fingerThread.quitSafely() // a new controller comes with a new thread
        if (screenOffRegistered) {
            try { service.unregisterReceiver(screenOff) } catch (_: Throwable) {}
            screenOffRegistered = false
        }
    }

    /**
     * Stop being controlled (screen off, "Stop being controlled" in the trackpad screen): the holder
     * gets `ctl_leave` (with our edge and rel if it entered through one), the cursor goes away.
     */
    fun releaseControl(why: String) {
        val h = lease.holder ?: controllerId ?: run { if (cursor.visible) cursor.hide(); return }
        Log.i(TAG, "releasing control of $h: $why")
        if (h == controllerId) { leaveToController(); cursor.hide(); return }
        lease.clear()
        syncLeaseBubble()
        PeerBus.send(h, JSONObject().put("t", "ctl_leave"))
        leaveLocal()
    }

    /** The holder is gone (session ended, silent for 10 s): hide everything, release everything. */
    private fun dropHolder(h: String) {
        applyCarry(carry.onPeerGone(h))
        lease.onPeerGone(h)
        if (controllerId == h || controllerId == null) leaveLocal() else releaseAll()
        syncLeaseBubble()
    }

    fun onConfigurationChanged() = main.post {
        cursor.updateScreen()
        x = clampX(x); y = clampY(y)
        if (cursor.visible) cursor.showAt(x, y)
    }

    // ---------------------------------------------------------------- bus entry points

    fun onControl(peerId: String, msg: JSONObject) {
        // When it came, not when the main thread got to it: a busy main thread hands scrolls over in clumps, and the
        // scroll finger reads the fingers' speed from these times.
        if (msg.optString("t") == "ptr_scroll") msg.put(RX, SystemClock.uptimeMillis())
        main.post {
            try { handle(peerId, msg) } catch (t: Throwable) { Log.w(TAG, "Bad control message ${msg.optString("t")}", t) }
        }
    }

    fun onPeers(peers: List<PeerInfo>) {
        main.post {
            for (p in peers) { peerNames[p.id] = p.name; peerPlatforms[p.id] = p.platform }
            if (guest != null && peers.none { it.id == guest }) { guest = null; guestFor = null }
            val h = lease.holder
            // Explicit or implicit holder: its cursor must not outlive its session (§8.6 "No stray state").
            if (h != null && peers.none { it.id == h }) dropHolder(h)
            val c = controllerId
            if (c != null && peers.none { it.id == c }) leaveLocal()
            if (lease.holder == null && controllerId == null && cursor.visible && !cursor.fadingOut) cursor.hide()
        }
    }

    private fun handle(peerId: String, msg: JSONObject) {
        val type = msg.optString("t")
        lease.driving = InputRouter.driving
        when (type) {
            "ctl_enter" -> {
                if (!lease.enterAllowed(peerId)) {
                    // §8.6 "No loops": we are driving this peer right now.
                    Log.i(TAG, "ctl_enter from $peerId -> ctl_leave loop")
                    PeerBus.send(peerId, JSONObject().put("t", "ctl_leave").put("reason", "loop"))
                    return
                }
                val ok = try {
                    enter(peerId, msg.optString("edge", "left"), num(msg, "rel", 0.5f).coerceIn(0f, 1f))
                } catch (t: Throwable) {
                    Log.w(TAG, "ctl_enter failed", t)
                    if (lease.onLeave(peerId)) leaveLocal()
                    false
                }
                syncLeaseBubble()
                // #72: the cursor came over to a dark screen: light it, as a hand reaching for the phone would.
                if (ok && ScreenWake.onCursor(service)) ScreenWake.wake(service)
                // §8.1: answer every ctl_enter at once so the controller never stays captured.
                val reply = if (TargetAck.reply(ok, cursor.shown) == TargetAck.Reply.ACK) {
                    JSONObject().put("t", TargetAck.ACK)
                } else {
                    if (ok && lease.onLeave(peerId)) { leaveLocal(); syncLeaseBubble() }
                    JSONObject().put("t", "ctl_leave").put("reason", TargetAck.UNAVAILABLE)
                }
                Log.i(TAG, "ctl_enter from $peerId -> ${reply.optString("t")} ${reply.optString("reason")}".trimEnd())
                PeerBus.send(peerId, reply)
                if (reply.optString("t") == TargetAck.ACK) {
                    PhoneUnlock.onCrossedIn(peerId)
                    welcomeKeyboard(msg.optString("from"), peerId)
                    main.postDelayed({ if (controllerId == peerId && ControlGuide.showOnce(service, isPc(peerId))) cursor.toFront() }, 700)
                }
                return
            }
            "ctl_leave" -> {
                val wasController = controllerId == peerId
                if (lease.onLeave(peerId) || wasController) {
                    lease.onHandBack(peerId, SystemClock.uptimeMillis())
                    leaveLocal()
                }
                syncLeaseBubble()
                return
            }
            // §8.8: only from the explicit (ctl_enter) holder; never lease input themselves.
            "drag_carry", "drag_drop", "drag_cancel" -> { onDrag(peerId, type, msg); return }
        }
        // §8.6 "Any keyboard": the computer the pointer came through types here on behalf of whoever holds the lease.
        if (msg.has("for") && (type == "key" || type == "action")) {
            if (peerId == guest && msg.optString("for") == lease.holder) keyOrAction(peerId, type, msg)
            else PeerBus.send(peerId, JSONObject().put("t", "kb_here").put("on", false))
            return
        }
        // ptr_* / key / action: lease rules (§8.6).
        when (val d = lease.onInput(peerId, SystemClock.uptimeMillis())) {
            is ControlLease.Decision.Drop -> {
                // Late moves from the controller we just handed back to: the fading cursor follows them.
                if (type == "ptr_move" && peerId == fadingFrom && SystemClock.uptimeMillis() - fadingAt < FADE_FOLLOW_MS) {
                    followFade(num(msg, "dx"), num(msg, "dy"))
                }
                d.busyTo?.let { to ->
                    val holderName = if (d.loop) com.shazan.airbridge.connection.Identity.name.ifBlank { com.shazan.airbridge.connection.ConnectionHub.app.getString(com.shazan.airbridge.R.string.this_phone_lc) }
                    else lease.holder?.let { peerNames[it] ?: lookupName(it) } ?: com.shazan.airbridge.connection.ConnectionHub.app.getString(com.shazan.airbridge.R.string.another_device)
                    PeerBus.send(to, JSONObject().put("t", "ctl_busy").put("holder", holderName))
                }
                return
            }
            is ControlLease.Decision.Accept -> {
                if (d.gained) syncLeaseBubble()
                scheduleLeaseExpiry()
                scheduleSilenceCheck()
            }
        }
        if (peerId == guestFor && type.startsWith("ptr_")) {
            // The hand is back at this pointer after a pause: so is the keyboard next to it, if it was used there meanwhile.
            val t = SystemClock.uptimeMillis()
            if (t - pointerAt > 1_500) guest?.let { tellGuest(it, true) }
            pointerAt = t
        }
        if (controllerId != null && peerId != controllerId && !toldShared && (type == "ptr_move" || type == "ptr_abs")) {
            // The holder reckons where its pointer is from its own moves; from now on that is wrong.
            toldShared = true
            controllerId?.let { PeerBus.send(it, JSONObject().put("t", TargetAck.ACK).put("shared", true)) }
        }
        when (type) {
            "ptr_abs" -> absolute(peerId, num(msg, "x", 0.5f), num(msg, "y", 0.5f))
            "ptr_move" -> move(peerId, num(msg, "dx"), num(msg, "dy"))
            "ptr_scroll" -> scroll(peerId, num(msg, "dx"), num(msg, "dy"), msg.optBoolean("px", false), msg.optString("ph"), msg.optLong(RX, SystemClock.uptimeMillis()))
            "ptr_btn" -> { keys.clicked(); button(peerId, msg.optInt("b", 0), msg.optBoolean("down", false)) }
            "ptr_click" -> { keys.clicked(); click(peerId, msg.optInt("b", 0), msg.optInt("n", 1)) }
            else -> keyOrAction(peerId, type, msg)
        }
    }

    private fun isPc(peerId: String) = peerPlatforms[peerId].let { it == "windows" || it == "linux" }

    private fun keyOrAction(peerId: String, type: String, msg: JSONObject) {
        if (type == "key" && ControlGuide.visible && msg.optInt("hid") in GUIDE_KEYS) {
            if (msg.optBoolean("down")) ControlGuide.done(service)
            return
        }
        when (type) {
            "key" -> keys.onKey(
                msg.optInt("hid", 0), msg.optBoolean("down", false), msg.optInt("mods", 0),
                msg.optBoolean("rep", false), msg.optString("text", "").ifEmpty { null },
                msg.optBoolean("mirror", false), pc = isPc(peerId),
            )
            "action" -> actions.perform(msg.optString("name"))
        }
    }

    // ---------------------------------------------------------------- any keyboard (§8.6)

    /** The computer whose keyboard also types here while [guestFor]'s pointer is here. */
    private var guest: String? = null
    private var guestFor: String? = null
    private var pointerAt = 0L
    private val peerPlatforms = HashMap<String, String>()

    /** [holder]'s pointer came here through [through]: a keyboard there now types here too. */
    private fun welcomeKeyboard(through: String, holder: String) {
        guest?.let { if (it != through) tellGuest(it, false) }
        guest = null; guestFor = null
        if (through.isEmpty() || through == holder || PeerBus.peers().none { it.id == through && CAP_KEYBOARDS in it.caps }) return
        guest = through; guestFor = holder
        pointerAt = SystemClock.uptimeMillis()
        tellGuest(through, true)
    }

    private fun tellGuest(id: String, on: Boolean) {
        Log.i(TAG, "keyboard of $id ${if (on) "types here for $guestFor" else "is back home"}")
        PeerBus.send(id, JSONObject().put("t", "kb_here").put("on", on).apply { if (on) put("for", guestFor) })
    }

    // ---------------------------------------------------------------- carried drag (§8.8)

    private fun onDrag(peerId: String, type: String, msg: JSONObject) {
        val id = if (msg.has("id")) msg.optLong("id", -1L) else -1L
        val effect = when (type) {
            "drag_carry" -> {
                val names = msg.optJSONArray("names").let { a -> (0 until (a?.length() ?: 0)).map { a!!.optString(it, "") } }
                val kinds = msg.optJSONArray("kinds").let { a -> (0 until (a?.length() ?: 0)).map { a!!.optString(it, "") } }
                val info = DragCarryTarget.info(
                    peerId, id.takeIf { it >= 0 }, names, kinds,
                    if (msg.has("count")) msg.optInt("count", 0) else null,
                    if (msg.has("totalBytes")) msg.optLong("totalBytes", 0L) else null,
                ) ?: return
                carry.onCarry(peerId, controllerId, info)
            }
            "drag_drop" -> carry.onDrop(peerId, id)
            else -> carry.onCancel(peerId, id)
        }
        applyCarry(effect)
    }

    private fun applyCarry(e: DragCarryTarget.Effect) {
        val res = service.resources
        when (e) {
            is DragCarryTarget.Effect.Show -> {
                val i = e.info
                val size = if (i.totalBytes > 0) android.text.format.Formatter.formatShortFileSize(service, i.totalBytes) else ""
                if (i.count <= 1) cursor.showGhost(i.firstName, size, i.kind, 1)
                else cursor.showGhost(res.getQuantityString(com.shazan.airbridge.R.plurals.drag_items, i.count, i.count),
                    size.ifEmpty { res.getString(com.shazan.airbridge.R.string.drag_and_more, i.firstName) }, i.kind, i.count)
                Log.i(TAG, "carry ${i.id} from ${i.from}: ${i.count} item(s)")
            }
            is DragCarryTarget.Effect.Dropped -> {
                val i = e.info
                cursor.hideGhost(dropped = true)
                val from = peerNames[i.from] ?: lookupName(i.from) ?: res.getString(com.shazan.airbridge.R.string.another_device)
                val text = if (i.count <= 1 && i.firstName.isNotEmpty()) res.getString(com.shazan.airbridge.R.string.drag_receiving_one, i.firstName, from)
                else res.getQuantityString(com.shazan.airbridge.R.plurals.drag_receiving_many, i.count, i.count, from)
                // The files themselves come as a normal §6 transfer right behind this, auto-accepted.
                if (cursor.visible) cursor.showNote(text) else com.shazan.airbridge.connection.ConnectionHub.toast(text)
                Log.i(TAG, "carry ${i.id} dropped by ${i.from}")
            }
            DragCarryTarget.Effect.Hide -> cursor.hideGhost(dropped = false)
            DragCarryTarget.Effect.None -> {}
        }
    }

    private fun lookupName(id: String): String? =
        try { PeerBus.peers().firstOrNull { it.id == id }?.name?.also { peerNames[id] = it } } catch (_: Throwable) { null }

    private fun scheduleLeaseExpiry() {
        val at = lease.nextExpiry() ?: return
        main.removeCallbacks(leaseExpiry)
        main.postAtTime(leaseExpiry, at + 1)
    }

    private fun checkLeaseExpiry() {
        // A button held still sends nothing: that is a hold (a chess piece picked up), not a controller gone quiet.
        if (btnDown) { main.removeCallbacks(leaseExpiry); main.postDelayed(leaseExpiry, 500); return }
        val released = lease.expire(SystemClock.uptimeMillis())
        if (released != null) {
            releaseAll() // implicit lease expired: release the holder's keys/buttons
            syncLeaseBubble()
        } else scheduleLeaseExpiry()
    }

    private fun scheduleSilenceCheck() {
        main.removeCallbacks(silenceCheck)
        if (lease.holder != null) main.postDelayed(silenceCheck, SILENCE_CHECK_MS)
    }

    /**
     * §5: hide the clipboard bubble while this phone is under a control lease; publish the holder
     * ("Controlling you", trackpad loop guard). Call after every lease change.
     */
    private fun syncLeaseBubble() {
        val h = lease.holder
        if (guest != null && h != guestFor) { guest?.let { tellGuest(it, false) }; guest = null; guestFor = null }
        if (h != reportedHolder) {
            reportedHolder = h
            InputRouter.setControlledBy(h)
            if (h != null) scheduleSilenceCheck() else main.removeCallbacks(silenceCheck)
        }
        val on = h != null
        if (on == leaseBubbleOn) return
        leaseBubbleOn = on
        NetHooks.setBubbleSuppressed("lease", on)
    }

    private fun num(m: JSONObject, k: String, def: Float = 0f): Float {
        val v = m.optDouble(k, def.toDouble())
        return if (v.isNaN() || v.isInfinite()) def else v.toFloat()
    }

    // ---------------------------------------------------------------- enter / leave

    /** Can we show a cursor and inject input right now? Re-tries the overlay once if it failed before. */
    private fun canBeTarget(): Boolean {
        cursor.updateScreen() // true size/orientation now, so `rel` maps to the matching edge point
        if (!cursor.attached) {
            cursor.attach()
            x = clampX(x); y = clampY(y)
        }
        val gestures = try {
            (service.serviceInfo?.capabilities ?: AccessibilityServiceInfo.CAPABILITY_CAN_PERFORM_GESTURES) and
                AccessibilityServiceInfo.CAPABILITY_CAN_PERFORM_GESTURES != 0
        } catch (_: Throwable) { true }
        return TargetAck.canAccept(com.shazan.airbridge.control.accessibility.ControlAccessibilityService.isRunning, cursor.attached, gestures, screenW, screenH)
    }

    /** Returns false (lease untouched) when this phone can't be a target right now. */
    private fun enter(peerId: String, edgeIn: String, rel: Float): Boolean {
        if (!canBeTarget()) {
            Log.w(TAG, "ctl_enter from $peerId: cannot show the cursor / inject input")
            return false
        }
        val prev = lease.onEnter(peerId, SystemClock.uptimeMillis())
        main.removeCallbacks(leaseExpiry)
        if (prev != null) {
            // Pre-empted: an edge controller gets its entry edge + current rel; an implicit
            // (trackpad/mirror) holder never entered through an edge and gets a bare ctl_leave.
            // One that only points or mirrors goes on alongside.
            if (prev == controllerId) PeerBus.send(prev, leaveMsg(entryEdge ?: "left", relAlong(entryEdge ?: "left")))
        }
        applyCarry(carry.onLeave(null)) // a new controller: any earlier carry is over
        releaseAll()
        main.removeCallbacks(idleHide)
        val edge = if (edgeIn in setOf("left", "right", "top", "bottom")) edgeIn else "left"
        controllerId = peerId
        toldShared = false
        entryEdge = edge
        edgeLeave.entered(SystemClock.uptimeMillis())
        edgePass.entered(SystemClock.uptimeMillis())
        val w = screenW - 1f
        val h = screenH - 1f
        when (edge) {
            "left" -> { x = 0f; y = rel * h }
            "right" -> { x = w; y = rel * h }
            "top" -> { x = rel * w; y = 0f }
            "bottom" -> { x = rel * w; y = h }
        }
        fadingFrom = null
        cursor.showAt(x, y, fade = true) // §8.6: fade in; ctl_ack goes out as the fade starts
        return true
    }

    /**
     * Our cursor went back through the entry edge: hand control back to the controller at once
     * (§8.6), then fade the cursor out while it keeps following the in-flight motion.
     */
    private fun leaveToController(visX: Float = x, visY: Float = y) {
        val c = controllerId ?: return
        val edge = entryEdge ?: "left"
        handOver(c, leaveMsg(edge, relAlong(edge)), visX, visY)
    }

    private fun handOver(c: String, msg: JSONObject, visX: Float, visY: Float) {
        applyCarry(carry.onLeave(c))
        PeerBus.send(c, msg)
        lease.clear()
        lease.onHandBack(c, SystemClock.uptimeMillis())
        syncLeaseBubble()
        releaseAll()
        controllerId = null
        entryEdge = null
        fadeX = visX; fadeY = visY
        fadingFrom = c
        fadingAt = SystemClock.uptimeMillis()
        cursor.moveTo(visX, visY)
        cursor.fadeOut()
    }

    /** Pushed out through another edge than the one it came in by: on to the device there, if there is one. True = it is gone. */
    private fun passesOn(peer: String, entry: String, dx: Float, dy: Float, nx: Float, ny: Float): Boolean {
        val w = screenW - 1f; val h = screenH - 1f
        val out = when { nx < 0f && entry != "left" -> "left"; nx > w && entry != "right" -> "right"; ny < 0f && entry != "top" -> "top"; ny > h && entry != "bottom" -> "bottom"; else -> null }
        if (out == null || carry.shown != null) { edgePass.push(0f, inward = out == null, SystemClock.uptimeMillis()); return false }
        if (passEdge != out) { passEdge = out; edgePass.push(0f, inward = true, SystemClock.uptimeMillis()) }
        val beyond = when (out) { "left" -> -nx; "right" -> nx - w; "top" -> -ny; else -> ny - h }
        // Sliding along an edge is not pushing through it.
        if (if (out == "left" || out == "right") kotlin.math.abs(dy) > kotlin.math.abs(dx) else kotlin.math.abs(dx) > kotlin.math.abs(dy)) return false
        val ready = PeerBus.peers()
        val exit = InputRouter.doors.at(out, (if (out == "left" || out == "right") clampY(ny) / max(1f, h) else clampX(nx) / max(1f, w)).coerceIn(0f, 1f), peer,
            passes = ready.any { it.id == peer && "ctl_pass" in it.caps }, ready = ready.filter { "ctl_target" in it.caps }.map { it.id }.toSet()) ?: return false
        if (!edgePass.push(beyond, inward = false, SystemClock.uptimeMillis())) return false
        val rel = Math.round(exit.rel * 10000) / 10000.0
        val msg = JSONObject().put("t", "ctl_leave").put("edge", out)
        if (exit.to != null) msg.put("to", exit.to).put("rel", rel) else msg.put("home", true).put("across", rel)
        Log.i(TAG, "pointer leaves by the $out edge, ${if (exit.to != null) "on to another device" else "home"}")
        handOver(peer, msg, nx, ny)
        return true
    }

    private var fadingFrom: String? = null
    private var fadingAt = 0L
    private var fadeX = 0f
    private var fadeY = 0f

    /** Visual only (nothing injected): the fading cursor follows past the edge, no clamp jump. */
    private fun followFade(dx: Float, dy: Float) {
        if (!cursor.fadingOut) return
        fadeX += dx * GAIN; fadeY += dy * GAIN
        cursor.moveTo(fadeX, fadeY)
    }

    private fun leaveLocal() {
        applyCarry(carry.onLeave(null))
        releaseAll()
        cursor.hide()
        fadingFrom = null
        controllerId = null
        entryEdge = null
    }

    private fun leaveMsg(edge: String, rel: Float) = JSONObject()
        .put("t", "ctl_leave").put("edge", edge).put("rel", Math.round(rel * 10000) / 10000.0)

    private fun relAlong(edge: String): Float = when (edge) {
        "left", "right" -> y / max(1f, screenH - 1f)
        else -> x / max(1f, screenW - 1f)
    }.coerceIn(0f, 1f)

    /** Release everything held (button, gesture, keys, scroll). */
    private fun releaseAll() {
        if (lease.holder == null) ControlGuide.hide()
        main.removeCallbacks(holdStart)
        drag?.let { it.moveTo(x, y); it.end() }
        drag = null
        btnDown = false
        cursor.setPressed(false)
        fin { stop() }
        keys.releaseAll()
    }

    /** Pointer input from a peer that is not the edge controller = trackpad/direct mode (§8.1). */
    private fun touch(peerId: String) {
        if (controllerId == null && com.shazan.airbridge.mirror.PhoneMirror.isStreamingTo(peerId)) {
            // That computer shows this screen in a window and draws its own pointer there; a second
            // cursor inside the picture would only lag behind it.
            if (cursor.visible) cursor.hide()
            return
        }
        if (controllerId == null) {
            if (!cursor.visible || cursor.fadingOut) cursor.showAt(x, y, fade = true)
            main.removeCallbacks(idleHide)
            main.postDelayed(idleHide, DIRECT_IDLE_HIDE_MS)
        }
    }

    // ---------------------------------------------------------------- pointer

    private fun move(peerId: String, dx: Float, dy: Float) {
        touch(peerId)
        val nx = x + dx * GAIN
        val ny = y + dy * GAIN
        val edge = entryEdge
        if (peerId == controllerId && edge != null && !btnDown) {
            val w = screenW - 1f
            val h = screenH - 1f
            val beyond = when (edge) { "left" -> -nx; "right" -> nx - w; "top" -> -ny; else -> ny - h }
            val towards = when (edge) { "left" -> -dx; "right" -> dx; "top" -> -dy; else -> dy }
            // A light but deliberate push leads back, as on the computers: the recoil of the push that brought the pointer here, or
            // reaching for something at that edge, doesn't throw it out again.
            if (edgeLeave.push(beyond, towards < 0f, SystemClock.uptimeMillis())) {
                // Visual position continues past the edge (unclamped) so there is no snap.
                leaveToController(clampX(x) + (nx - x).coerceIn(-LEAVE_PX * 4, LEAVE_PX * 4),
                    clampY(y) + (ny - y).coerceIn(-LEAVE_PX * 4, LEAVE_PX * 4))
                return
            }
            if (passesOn(peerId, edge, dx, dy, nx, ny)) return
        }
        x = clampX(nx)
        y = clampY(ny)
        cursor.moveTo(x, y)
        if (btnDown) {
            if (drag == null && hypot(x - downX, y - downY) > 8f * density) startDrag()
            drag?.moveTo(x, y)
        }
    }

    /** `ptr_abs`: normalised position on this display, no gain (§8.2). */
    private fun absolute(peerId: String, nx: Float, ny: Float) {
        touch(peerId)
        x = clampX(nx.coerceIn(0f, 1f) * (screenW - 1f))
        y = clampY(ny.coerceIn(0f, 1f) * (screenH - 1f))
        cursor.moveTo(x, y)
        if (btnDown) {
            if (drag == null && hypot(x - downX, y - downY) > 8f * density) startDrag()
            drag?.moveTo(x, y)
        }
    }

    private fun button(peerId: String, b: Int, down: Boolean) {
        touch(peerId)
        when (b) {
            0 -> if (down) leftDown() else leftUp()
            1 -> if (down) longPress(x, y)
        }
    }

    /** v1 "hold D": the primary button held from the keyboard at the cursor (moves drag). */
    internal fun keyButton(down: Boolean) { if (down) leftDown() else leftUp() }

    /** #72: the screen off (and locked, as the power button does) or on, from a computer's keys. */
    internal fun screenOff() { if (android.os.Build.VERSION.SDK_INT >= 28) service.performGlobalAction(AccessibilityService.GLOBAL_ACTION_LOCK_SCREEN) }
    internal fun screenOn() = ScreenWake.wake(service)

    private fun leftDown() {
        if (btnDown) return
        fin { stop() }
        btnDown = true
        downX = x; downY = y
        cursor.setPressed(true)
        val onGestureBar = downY >= screenH - GESTURE_BAR_DP * density
        main.postDelayed(holdStart, if (onGestureBar) GESTURE_BAR_HOLD_MS else HOLD_START_MS)
    }

    private fun leftUp() {
        if (!btnDown) return
        btnDown = false
        cursor.setPressed(false)
        main.removeCallbacks(holdStart)
        val d = drag
        if (d != null) {
            d.moveTo(x, y)
            d.end()
            drag = null
        } else {
            tap(downX, downY)
        }
    }

    private fun startDrag() {
        main.removeCallbacks(holdStart)
        regrabs = 0
        drag = newDrag(clampX(downX), clampY(downY)).also { it.begin(); it.moveTo(x, y) }
    }

    // Android cancels an injected finger when something new opens under it (a slider's value label, a chess piece lifted
    // into its own layer); a real finger carries on. Held, it goes down again where it is and goes on, a few times a press.
    private var regrabs = 0

    private fun newDrag(fx: Float, fy: Float): DragStroke = DragStroke(fx, fy) { cx, cy ->
        main.post {
            if (!btnDown || regrabs >= 3) return@post
            regrabs++
            drag = newDrag(cx, cy).also { it.begin(); it.moveTo(x, y) }
        }
    }

    private fun click(peerId: String, b: Int, n: Int) {
        touch(peerId)
        fin { stop() }
        when (b) {
            0 -> if (n <= 1) tap(x, y)
            else {
                // n:2 right after our own single tap = second click of a double click.
                val recent = SystemClock.uptimeMillis() - lastTapAt < DOUBLE_TAP_WINDOW_MS &&
                    hypot(x - lastTapX, y - lastTapY) < 30f * density
                if (recent) tap(x, y) else doubleTap(x, y)
            }
            1 -> longPress(x, y)
        }
    }

    // A two-finger swipe down that starts with the cursor at the very top: the notification shade (the scroll finger keeps
    // clear of that strip, so it never opened it).
    private var shadePull = false
    private var shadePulled = 0f
    private var shadeFired = false
    private var shadeSeenAt = 0L
    private var shadeOpenedAt = 0L

    /** True when this scroll event belongs to a pull on the shade (and is used up by it). */
    private fun pullsShade(fingerDy: Float, px: Boolean, phase: String): Boolean {
        val now = SystemClock.uptimeMillis()
        if (shadePull && now - shadeSeenAt > 300) shadePull = false // that swipe is over
        if (!shadePull) {
            if (!px || fin { down } || phase == "end" || phase == "glide" || y > SHADE_ZONE_DP * density || fingerDy <= 0f) return false
            shadePull = true; shadePulled = 0f; shadeFired = false
        }
        shadeSeenAt = now
        if (phase == "end" || phase == "glide") { if (phase == "end") shadePull = false; return true }
        shadePulled += fingerDy
        if (shadePulled < -8f * density) { shadePull = false; return false } // went up after all: an ordinary scroll
        if (!shadeFired && shadePulled > SHADE_PULL_DP * density) {
            shadeFired = true
            val again = now - shadeOpenedAt < SHADE_AGAIN_MS
            service.performGlobalAction(if (again) AccessibilityService.GLOBAL_ACTION_QUICK_SETTINGS else AccessibilityService.GLOBAL_ACTION_NOTIFICATIONS)
            shadeOpenedAt = now
        }
        return true
    }

    private fun scroll(peerId: String, dx: Float, dy: Float, px: Boolean, phase: String, at: Long) {
        touch(peerId)
        if (btnDown) return
        // Positive dy = content moves up = finger moves up (§8.2); dx by analogy. A mirror window has already worked out how
        // far the picture under the fingers is (§8.7); through the cursor a point on the other device is about a dp here.
        val mirrored = controllerId == null && com.shazan.airbridge.mirror.PhoneMirror.isStreamingTo(peerId)
        val k = if (!px) 32f * density else if (mirrored) GAIN else SCROLL_GAIN * density
        if (pullsShade(-dy * k, px, phase)) return
        val cx = x; val cy = y
        fin { feed(-dx * k, -dy * k, cx, cy, when {
            !px -> ScrollFinger.Phase.NOTCH
            phase == "move" -> ScrollFinger.Phase.MOVE
            phase == "end" -> ScrollFinger.Phase.END
            phase == "glide" -> ScrollFinger.Phase.GLIDE
            else -> ScrollFinger.Phase.UNKNOWN
        }, at) }
    }

    // The scroll finger keeps time on a thread of its own. On the main thread it waited for whatever else ran there, and
    // when the screen being scrolled is AirBridge's own, that is the drawing of the very list it scrolls: the next step
    // went out 20 to 50 ms late, and the list stopped and started. Everything it does is under [fingerLock], so a click
    // on the main thread still lifts it before the click goes out.
    private val fingerThread = android.os.HandlerThread("airbridge-scroll", android.os.Process.THREAD_PRIORITY_DISPLAY).apply { start() }
    private val fingerH = android.os.Handler(fingerThread.looper)
    private val fingerLock = Any()
    private inline fun <T> fin(block: ScrollFinger.() -> T): T = synchronized(fingerLock) { finger.block() }

    /** Two fingers on the other device are one finger here: [ScrollFinger]. */
    private val finger = ScrollFinger(object : ScrollFinger.Pad {
        private var stroke: GestureDescription.StrokeDescription? = null
        override val width get() = screenW
        override val height get() = screenH
        override val density get() = this@TargetController.density
        override val slop = android.view.ViewConfiguration.get(service).scaledTouchSlop.toFloat()
        override fun now() = SystemClock.uptimeMillis()
        override fun later(ms: Long, run: () -> Unit) { fingerH.postDelayed({ synchronized(fingerLock) { run() } }, ms) }
        override fun touch(x0: Float, y0: Float, x1: Float, y1: Float, ms: Long, first: Boolean, last: Boolean, done: (Boolean) -> Unit): Boolean {
            val path = Path().apply { moveTo(x0, y0); lineTo(x1, y1) }
            val s = try {
                if (first) GestureDescription.StrokeDescription(path, 0, ms, !last)
                else (stroke ?: return false).continueStroke(path, 0, ms, !last)
            } catch (t: Throwable) { Log.w(TAG, "scroll", t); return false }
            stroke = s
            return dispatch(s, object : AccessibilityService.GestureResultCallback() {
                override fun onCompleted(g: GestureDescription?) { synchronized(fingerLock) { done(true) } }
                override fun onCancelled(g: GestureDescription?) { synchronized(fingerLock) { done(false) } }
            }, fingerH)
        }
    })

    // ---------------------------------------------------------------- gestures

    private fun point(x: Float, y: Float): Path {
        val cx = clampX(x); val cy = clampY(y)
        return Path().apply { moveTo(cx, cy); lineTo(if (cx > 1f) cx - 0.1f else cx + 0.1f, cy) }
    }

    internal fun tap(x: Float, y: Float) {
        dispatch(GestureDescription.StrokeDescription(point(x, y), 0, 30))
        lastTapAt = SystemClock.uptimeMillis(); lastTapX = x; lastTapY = y
    }

    private fun doubleTap(x: Float, y: Float) {
        val g = GestureDescription.Builder()
            .addStroke(GestureDescription.StrokeDescription(point(x, y), 0, 30))
            .addStroke(GestureDescription.StrokeDescription(point(x, y), 110, 30))
            .build()
        dispatchGesture(g, null)
        lastTapAt = SystemClock.uptimeMillis(); lastTapX = x; lastTapY = y
    }

    internal fun longPress(x: Float, y: Float) {
        dispatch(GestureDescription.StrokeDescription(point(x, y), 0, 650))
    }

    /** Directional swipe at the cursor; direction = finger movement. The finger goes down where it has room to move and clear of
     *  the edges, where Android would take it for Back, Home or the notification shade. */
    internal fun swipe(dir: String) {
        fin { stop() }
        val (sx, ex, sy, ey) = SwipePath.of(dir, clampX(x), clampY(y), screenW.toFloat(), screenH.toFloat(), service.resources.displayMetrics.density) ?: return
        dispatch(GestureDescription.StrokeDescription(Path().apply { moveTo(sx, sy); lineTo(ex, ey) }, 0, 150))
    }

    /** All apps: the swipe a hand makes, from the home screen, and only once that is really in front: inside an app it would scroll
     *  the page. Not Android's own "all apps" action: called while an app is still closing it crashes Google's home screen. */
    internal fun appDrawerSwipe() {
        fin { stop() }
        if (TypingAccessibilityService.homeInFront() != true) service.performGlobalAction(AccessibilityService.GLOBAL_ACTION_HOME)
        val since = android.os.SystemClock.uptimeMillis()
        fun swipeWhenHome() {
            val waited = android.os.SystemClock.uptimeMillis() - since
            val home = TypingAccessibilityService.homeInFront()
            if (home == false && waited < 3_000 || home == null && waited < 450) { main.postDelayed({ swipeWhenHome() }, 60); return }
            if (home == false) return
            main.postDelayed({
                val cx = screenW / 2f
                dispatch(GestureDescription.StrokeDescription(Path().apply { moveTo(cx, screenH * 0.8f); lineTo(cx, screenH * 0.15f) }, 0, 180))
            }, if (waited < 60) 0 else 250)
        }
        swipeWhenHome()
    }

    private fun dispatch(stroke: GestureDescription.StrokeDescription, cb: AccessibilityService.GestureResultCallback? = null, on: android.os.Handler = main): Boolean =
        dispatchGesture(GestureDescription.Builder().addStroke(stroke).build(), cb, on)

    private fun dispatchGesture(g: GestureDescription, cb: AccessibilityService.GestureResultCallback?, on: android.os.Handler = main): Boolean = try {
        service.dispatchGesture(g, cb, on)
    } catch (t: Throwable) {
        Log.w(TAG, "dispatchGesture failed", t); false
    }

    internal fun clampX(v: Float) = v.coerceIn(0f, max(0f, screenW - 1f))
    internal fun clampY(v: Float) = v.coerceIn(0f, max(0f, screenH - 1f))

    /**
     * A real-time finger: one open stroke continued segment by segment (`willContinue`), each new
     * segment dispatched only after the previous completes so continuations never cancel each other.
     */
    private inner class DragStroke(private var lastX: Float, private var lastY: Float, private val onCancel: (Float, Float) -> Unit = { _, _ -> }) {
        private var stroke: GestureDescription.StrokeDescription? = null
        private var wantX = lastX
        private var wantY = lastY
        private var queued = 0 // one piece plays, one waits: Android joins them without a gap
        private var ending = false
        private var dead = false
        private var lifted = false

        fun begin() {
            val sx = lastX
            lastX = if (sx > 1f) sx - 1f else sx + 1f
            send(GestureDescription.StrokeDescription(Path().apply { moveTo(sx, lastY); lineTo(lastX, lastY) }, 0, SEGMENT_MS, true))
        }

        fun moveTo(x: Float, y: Float) { wantX = clampX(x); wantY = clampY(y); pump() }

        fun end() { ending = true; pump() }

        private fun pump() {
            val prev = stroke ?: return
            if (dead || lifted || queued >= 1) return
            // Held still, the finger stays down: Android drops a continued stroke that isn't continued, so a press held on a
            // chess piece and then moved was lost entirely. A sub-pixel nudge keeps it down (and a long press still counts).
            var tx = wantX; var ty = wantY
            if (tx == lastX && ty == lastY) tx = if (lastX > 1f) lastX - 1f else lastX + 1f
            val path = Path().apply { moveTo(lastX, lastY); lineTo(tx, ty) }
            lastX = tx; lastY = ty
            val s = try { prev.continueStroke(path, 0, SEGMENT_MS, !ending) } catch (t: Throwable) { dead = true; return }
            send(s)
        }

        private fun send(s: GestureDescription.StrokeDescription) {
            stroke = s
            if (!s.willContinue()) lifted = true
            queued++
            val ok = dispatch(s, object : AccessibilityService.GestureResultCallback() {
                override fun onCompleted(g: GestureDescription?) {
                    queued--
                    if (!s.willContinue()) dead = true else pump()
                }
                override fun onCancelled(g: GestureDescription?) {
                    queued--
                    if (dead) return
                    dead = true
                    if (!ending) onCancel(lastX, lastY)
                }
            })
            if (!ok) { queued--; dead = true }
        }
    }
}
