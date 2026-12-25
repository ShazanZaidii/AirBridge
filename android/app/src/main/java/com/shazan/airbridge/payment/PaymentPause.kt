package com.shazan.airbridge.payment

import android.Manifest
import android.app.AppOpsManager
import android.app.usage.UsageEvents
import android.app.usage.UsageStatsManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.database.ContentObserver
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.os.Process
import android.os.SystemClock
import android.provider.Settings
import android.util.Log
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityNodeInfo
import androidx.core.content.ContextCompat
import com.shazan.airbridge.app.AirBridgeService
import com.shazan.airbridge.connection.ConnectionHub
import com.shazan.airbridge.connection.PeerStatus
import com.shazan.airbridge.control.accessibility.TypingAccessibilityService
import kotlin.coroutines.resume
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withTimeoutOrNull

/**
 * UPI and banking apps (Paytm shows "Suspicious App Detected: remove the app or disable its Accessibility permission")
 * refuse to run while an accessibility service from outside the Play Store is on. AirBridge never hides its services,
 * and never switches them off unless it can switch them back on by itself (`WRITE_SECURE_SETTINGS`):
 *
 *  1. **While a banking/UPI app is opening or in front** (and back on right after):
 *     - **Icon-tap fast path (`TYPE_VIEW_CLICKED` in [TypingAccessibilityService]):** matches taps on a protected app's
 *       icon on the Home launcher, Recents, notification shade or app chooser, switching our services off synchronously
 *       before the banking app's process finishes starting.
 *     - **Window-appear fast path (`TYPE_WINDOW_STATE_CHANGED` in [TypingAccessibilityService]):** catches deep links,
 *       `upi://` intents and quick-switch gestures by exact package name the moment the window appears.
 *     - **Adaptive `UsageEvents` watcher (`PACKAGE_USAGE_STATS`):** catches `SHORTCUT_INVOCATION`, `USER_INTERACTION`
 *       and `ACTIVITY_RESUMED` (burst-polling at 35 ms whenever the launcher pauses for an app launch, and working even
 *       when [TypingAccessibilityService] is off), and restores the services once the banking app leaves.
 *  2. **While no device has been connected for a minute** (and back on the moment one connects): the services are
 *     switched off and the watcher sleeps with zero polling.
 *
 * What was taken out is stored on disk immediately via `apply()`, so a kill, crash or reboot in between is repaired
 * on the next start without stalling the launch race on a synchronous fsync.
 */
object PaymentPause {
    private const val TAG = "AirBridgePayPause"
    const val PREF_ENABLED = "PAYMENT_PAUSE"
    private const val PREF_REMOVED = "PAYMENT_PAUSE_REMOVED"
    private const val PREF_REASON = "PAYMENT_PAUSE_REASON"
    /** Wall-clock time a device was last seen connected: a restarted watcher counts the minute from then, not from its own start. */
    private const val PREF_LAST_CONNECTED = "PAYMENT_PAUSE_LAST_CONNECTED"
    private const val REASON_PAYMENT = "payment"
    private const val REASON_IDLE = "idle"
    private const val PREFS = "AirBridgePrefs"

    /** Back on this long after the payment app left, so moving between its screens doesn't flap the services. */
    private const val GRACE_MS = 1500L

    /** Cold-start grace after a speculative icon-tap pause before UsageEvents confirms the banking app opened. */
    private const val SPECULATIVE_GRACE_MS = 3_000L

    /** Steady-state UsageEvents overlap: small enough to keep each IPC tiny while covering event flush lag. */
    private const val STEADY_OVERLAP_MS = 1_500L

    /** How far back the first look (or after screen-on) goes, to know which app is already in front. */
    private const val LOOKBACK_MS = 10 * 60_000L

    /** Burst-poll duration after the launcher pauses (an app launch is actively in flight). */
    private const val LAUNCH_BURST_MS = 1_500L

    /** No device connected for this long: the accessibility services go off. */
    const val IDLE_MS = 60_000L

    /** After a (re)start the watcher still waits this long for devices to reconnect by themselves before switching off. */
    private const val START_GRACE_MS = 15_000L

    /**
     * [paused]: off because a payment app is opening or in front. [idleOff]: off because no device is connected.
     * Either way it is AirBridge that switched them off, not the user.
     */
    data class State(val paused: Boolean = false, val app: String? = null, val idleOff: Boolean = false) {
        val ownOff: Boolean get() = paused || idleOff
    }

    private val _state = MutableStateFlow(State())
    val state: StateFlow<State> = _state

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val lock = Any()
    @Volatile private var supervisor: Job? = null
    @Volatile private var pollJob: Job? = null

    /** Cached flags and launch-surface / icon-label tables for O(1) zero-I/O checks inside onAccessibilityEvent. */
    @Volatile private var enabledCache = false
    @Volatile private var secureCache = false
    @Volatile private var homePackages: Set<String> = emptySet()
    @Volatile private var labelMap: Map<String, String> = emptyMap()
    @Volatile private var labelVersion = -1
    @Volatile private var speculativeUntil = 0L

    /** Something the coordinator reacts to changed (connection, services list, the switch). */
    private val wake = Channel<Unit>(Channel.CONFLATED)
    /** The services list or pause state changed: the poll loop wakes immediately. */
    private val pollWake = Channel<Unit>(Channel.CONFLATED)

    /** Off on a TV (#52): it has no UPI apps, and no usage access page to give. */
    fun isEnabled(ctx: Context): Boolean = !com.shazan.airbridge.app.Tv.isTv(ctx) && prefs(ctx).getBoolean(PREF_ENABLED, true)

    fun setEnabled(ctx: Context, on: Boolean) {
        prefs(ctx).edit().putBoolean(PREF_ENABLED, on).apply()
        enabledCache = !com.shazan.airbridge.app.Tv.isTv(ctx) && on
        ensureRunning(ctx)
        wake.trySend(Unit)
        pollWake.trySend(Unit)
    }

    private const val PREF_IDLE = "IDLE_OFF_ENABLED"
    private const val PREF_IDLE_SEEN = "IDLE_OFF_SEEN"

    /** Accessibility services switch off after a minute with no computer connected. On unless the user said otherwise. */
    fun idleAllowed(ctx: Context): Boolean = prefs(ctx).getBoolean(PREF_IDLE, true)

    fun setIdleAllowed(ctx: Context, on: Boolean) {
        prefs(ctx).edit().putBoolean(PREF_IDLE, on).putBoolean(PREF_IDLE_SEEN, true).apply()
        ensureRunning(ctx)
        wake.trySend(Unit)
    }

    /** The setup guide explained it once (keep or turn off): that step is done. */
    fun idleSeen(ctx: Context): Boolean = prefs(ctx).getBoolean(PREF_IDLE_SEEN, false)
    fun markIdleSeen(ctx: Context) { prefs(ctx).edit().putBoolean(PREF_IDLE_SEEN, true).apply() }

    fun hasUsageAccess(ctx: Context): Boolean = try {
        val ops = ctx.getSystemService(AppOpsManager::class.java)
        @Suppress("DEPRECATION")
        val mode = if (Build.VERSION.SDK_INT >= 29) ops.unsafeCheckOpNoThrow(AppOpsManager.OPSTR_GET_USAGE_STATS, Process.myUid(), ctx.packageName)
        else ops.checkOpNoThrow(AppOpsManager.OPSTR_GET_USAGE_STATS, Process.myUid(), ctx.packageName)
        mode == AppOpsManager.MODE_ALLOWED
    } catch (_: Exception) { false }

    fun canSwitchSecurely(ctx: Context): Boolean =
        ctx.checkSelfPermission(Manifest.permission.WRITE_SECURE_SETTINGS) == PackageManager.PERMISSION_GRANTED

    private fun connected(): Boolean = ConnectionHub.status.value.values.any { it == PeerStatus.CONNECTED }

    /** Start the watcher (idempotent) and repair a switch-off that a kill or reboot left behind. */
    fun ensureRunning(ctx: Context) {
        val app = ctx.applicationContext
        enabledCache = isEnabled(app)
        secureCache = canSwitchSecurely(app)
        if (supervisor?.isActive == true) return
        synchronized(lock) {
            if (supervisor?.isActive == true) return
            if (leftover(app).isNotEmpty()) {
                _state.value = if (prefs(app).getString(PREF_REASON, null) == REASON_IDLE) State(idleOff = true) else State(paused = true)
            }
            scope.launch(Dispatchers.IO) {
                PaymentApps.loadExtra(app)
                rebuildCaches(app)
            }
            supervisor = scope.launch {
                while (isActive) {
                    try { coordinate(app) }
                    catch (e: CancellationException) { throw e }
                    catch (t: Throwable) { Log.w(TAG, "watcher restarting", t); delay(5_000) }
                }
            }
        }
    }

    /** Re-checks permission/caches right away (e.g. when Settings resumes after the user grants WRITE_SECURE_SETTINGS). */
    fun refresh(ctx: Context) {
        val app = ctx.applicationContext
        enabledCache = isEnabled(app)
        secureCache = canSwitchSecurely(app)
        wake.trySend(Unit)
        pollWake.trySend(Unit)
    }

    /** Called when [TypingAccessibilityService] connects so launcher packages and banking app labels are ready. */
    fun onTypingServiceConnected(ctx: Context) {
        val app = ctx.applicationContext
        ensureRunning(app)
        scope.launch(Dispatchers.IO) {
            PaymentApps.loadExtra(app)
            rebuildCaches(app)
        }
    }

    /** Called when the user adds or removes banking apps in Settings. */
    fun refreshLabels(ctx: Context) {
        val app = ctx.applicationContext
        scope.launch(Dispatchers.IO) { rebuildCaches(app) }
    }

    // ------------------------------------------------------------------ fast event-driven path (TypingAccessibilityService)

    /**
     * Runs on the accessibility callback thread with zero I/O on non-matching events:
     *  - `TYPE_WINDOW_STATE_CHANGED`: exact package match the instant a banking app's window appears.
     *  - `TYPE_VIEW_CLICKED`: matches taps on a protected banking app's icon in a launcher, Recents,
     *    notification shade or app chooser, switching our services off before the banking app boots.
     */
    fun onAccessibilityEvent(ctx: Context, event: AccessibilityEvent) {
        if (!enabledCache || !secureCache || !AirBridgeService.isRunning) return
        val st = _state.value
        if (st.paused || st.idleOff) return
        val pkg = event.packageName?.toString() ?: return
        when (event.eventType) {
            AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED -> {
                if (PaymentApps.isPayment(pkg)) {
                    pause(ctx.applicationContext, pkg, speculative = false, source = "window")
                }
            }
            AccessibilityEvent.TYPE_VIEW_CLICKED -> {
                val homes = homePackages
                if (!PaymentLaunchMatch.isLaunchSurface(pkg, homes)) return
                val labels = labelMap
                if (labels.isEmpty()) return
                var matched = matchEvent(event, labels)
                if (matched == null && pkg in homes && event.text.isEmpty() && event.contentDescription.isNullOrBlank()) {
                    val src = try { event.source } catch (_: Throwable) { null }
                    if (src != null) {
                        try { matched = matchNode(src, labels) } finally {
                            @Suppress("DEPRECATION") try { src.recycle() } catch (_: Throwable) {}
                        }
                    }
                }
                if (matched != null) {
                    pause(ctx.applicationContext, matched, speculative = true, source = "click")
                }
            }
        }
    }

    private fun matchEvent(event: AccessibilityEvent, labels: Map<String, String>): String? {
        val list = ArrayList<CharSequence?>(event.text.size + 1)
        for (t in event.text) list.add(t)
        if (!event.contentDescription.isNullOrBlank()) list.add(event.contentDescription)
        return PaymentLaunchMatch.matchLabel(list, labels)
    }

    private fun matchNode(node: AccessibilityNodeInfo, labels: Map<String, String>): String? {
        val list = ArrayList<CharSequence?>(4)
        if (!node.text.isNullOrBlank()) list.add(node.text)
        if (!node.contentDescription.isNullOrBlank()) list.add(node.contentDescription)
        PaymentLaunchMatch.matchLabel(list, labels)?.let { return it }
        val count = node.childCount.coerceAtMost(4)
        for (i in 0 until count) {
            val child = try { node.getChild(i) } catch (_: Throwable) { null } ?: continue
            try {
                list.clear()
                if (!child.text.isNullOrBlank()) list.add(child.text)
                if (!child.contentDescription.isNullOrBlank()) list.add(child.contentDescription)
                PaymentLaunchMatch.matchLabel(list, labels)?.let { return it }
            } finally {
                @Suppress("DEPRECATION") try { child.recycle() } catch (_: Throwable) {}
            }
        }
        return null
    }

    private fun rebuildCaches(ctx: Context) {
        val pm = ctx.packageManager
        val homes = LinkedHashSet<String>()
        try {
            val homeIntent = Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_HOME)
            for (ri in pm.queryIntentActivities(homeIntent, PackageManager.MATCH_DEFAULT_ONLY)) {
                val p = ri.activityInfo?.packageName ?: continue
                if (p !in PaymentLaunchMatch.NOT_LAUNCHERS) homes.add(p)
            }
            for (ri in pm.queryIntentActivities(homeIntent, 0)) {
                val p = ri.activityInfo?.packageName ?: continue
                if (p !in PaymentLaunchMatch.NOT_LAUNCHERS) homes.add(p)
            }
        } catch (t: Throwable) { Log.w(TAG, "home packages", t) }
        homePackages = homes

        val targetPkgs = PaymentApps.allPackages()
        val map = HashMap<String, String>(targetPkgs.size * 2)
        try {
            val launcherIntent = Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER)
            for (ri in pm.queryIntentActivities(launcherIntent, 0)) {
                val p = ri.activityInfo?.packageName ?: continue
                if (p !in targetPkgs) continue
                // Index both the launcher icon label and the application label (e.g. "GPay" vs "Google Pay").
                try {
                    val actLabel = PaymentLaunchMatch.normalize(ri.loadLabel(pm))
                    if (actLabel.isNotEmpty()) map[actLabel] = p
                } catch (_: Throwable) {}
                try {
                    val appLabel = PaymentLaunchMatch.normalize(ri.activityInfo.applicationInfo.loadLabel(pm))
                    if (appLabel.isNotEmpty()) map[appLabel] = p
                } catch (_: Throwable) {}
            }
        } catch (t: Throwable) { Log.w(TAG, "launcher labels", t) }
        for (p in targetPkgs) {
            try {
                val appLabel = PaymentLaunchMatch.normalize(pm.getApplicationLabel(pm.getApplicationInfo(p, 0)))
                if (appLabel.isNotEmpty()) map.putIfAbsent(appLabel, p)
            } catch (_: Throwable) {}
        }
        labelMap = map
        labelVersion = PaymentApps.version
    }

    // ------------------------------------------------------------------ coordinator: events only, no polling

    private suspend fun coordinate(ctx: Context) = coroutineScope {
        val obs = object : ContentObserver(Handler(Looper.getMainLooper())) {
            override fun onChange(selfChange: Boolean) { wake.trySend(Unit); pollWake.trySend(Unit) }
        }
        ctx.contentResolver.registerContentObserver(Settings.Secure.getUriFor(Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES), false, obs)
        val watch = launch { ConnectionHub.status.collect { wake.trySend(Unit) } }
        try {
            var noDeviceSince = 0L
            // If the process was killed and restarted while no device was around, the minute has partly run already.
            var carriedAge = (System.currentTimeMillis() - prefs(ctx).getLong(PREF_LAST_CONNECTED, 0L)).coerceIn(0L, IDLE_MS)
            if (prefs(ctx).getLong(PREF_LAST_CONNECTED, 0L) == 0L) carriedAge = 0L
            var wasConnected = connected()
            if (wasConnected) prefs(ctx).edit().putLong(PREF_LAST_CONNECTED, System.currentTimeMillis()).apply()
            while (isActive) {
                val now = SystemClock.elapsedRealtime()
                val isConn = connected()
                if (isConn != wasConnected) {
                    // The moment a device went away (or came): what a restarted watcher counts from.
                    prefs(ctx).edit().putLong(PREF_LAST_CONNECTED, System.currentTimeMillis()).apply()
                    wasConnected = isConn
                    carriedAge = 0L
                }
                val enabled = isEnabled(ctx)
                val secure = canSwitchSecurely(ctx)
                enabledCache = enabled
                secureCache = secure
                val st = _state.value
                // Never switch accessibility services off unless we can switch them back on by ourselves.
                if (!secure) {
                    noDeviceSince = 0
                    stopPoll()
                    if (st.ownOff) restoreEntries(ctx)
                    withTimeoutOrNull(10_000) { wake.receive() }
                    continue
                }
                val hasEntries = ourEntries(ctx).isNotEmpty()
                val plan = IdleLogic.decide(
                    enabled = enabled, connected = isConn, paused = st.paused, idleOff = st.idleOff,
                    hasEntries = hasEntries, noDeviceForMs = if (noDeviceSince == 0L) 0L else now - noDeviceSince,
                    idleAllowed = idleAllowed(ctx),
                )
                when (plan) {
                    IdleLogic.Plan.Disabled -> { noDeviceSince = 0; stopPoll(); if (st.ownOff) restoreEntries(ctx); wake.receive() }
                    IdleLogic.Plan.Active -> {
                        noDeviceSince = 0
                        if (st.idleOff && !restoreEntries(ctx)) { withTimeoutOrNull(5_000) { wake.receive() }; continue }
                        armPoll(ctx)
                        wake.receive()
                    }
                    IdleLogic.Plan.AdoptManual -> { noDeviceSince = 0; adoptManual(ctx); armPoll(ctx) }
                    IdleLogic.Plan.Sleep -> {
                        noDeviceSince = 0
                        // Keep watching for banking apps whenever our services are on (e.g. idle-off disabled) or paused.
                        if (!st.idleOff && (hasEntries || st.paused)) armPoll(ctx) else stopPoll()
                        wake.receive()
                    }
                    IdleLogic.Plan.Wait -> {
                        // Services are still on during the 60 s wait after disconnect: watch for banking apps meanwhile.
                        armPoll(ctx)
                        if (noDeviceSince == 0L) noDeviceSince = now - minOf(carriedAge, IDLE_MS - START_GRACE_MS)
                        val left = IDLE_MS - (now - noDeviceSince)
                        if (left > 0) withTimeoutOrNull(left) { wake.receive() }
                    }
                    IdleLogic.Plan.GoIdle -> {
                        noDeviceSince = 0; carriedAge = 0L
                        if (!enterIdleOff(ctx)) wake.receive()
                    }
                }
            }
        } finally {
            watch.cancel()
            try { ctx.contentResolver.unregisterContentObserver(obs) } catch (_: Exception) {}
        }
    }

    private fun armPoll(ctx: Context) {
        if (pollJob?.isActive == true) return
        synchronized(lock) {
            if (pollJob?.isActive == true) return
            pollJob = scope.launch {
                while (isActive) {
                    try { poll(ctx); return@launch }
                    catch (e: CancellationException) { throw e }
                    catch (t: Throwable) { Log.w(TAG, "poll restarting", t); delay(5_000) }
                }
            }
        }
    }

    private fun stopPoll() { pollJob?.cancel(); pollJob = null }

    // ------------------------------------------------------------------ poll: adaptive UsageEvents fallback & resume tracker

    /** Watches for a payment app in front and restores services once it leaves. Ends when idleOff, disabled or without WRITE_SECURE_SETTINGS. */
    private suspend fun poll(ctx: Context) {
        val power = ctx.getSystemService(PowerManager::class.java)
        val stats = ctx.getSystemService(UsageStatsManager::class.java)
        var fg = Front(null, null)
        var beat = 0L
        var since = System.currentTimeMillis() - LOOKBACK_MS
        var firstLook = true
        var leftAt = 0L
        var launcherPausedUntil = 0L
        while (scope.isActive) {
            if (_state.value.idleOff || !isEnabled(ctx) || !canSwitchSecurely(ctx)) return
            if (labelVersion != PaymentApps.version) {
                try { rebuildCaches(ctx) } catch (_: Throwable) {}
            }
            val watching = hasUsageAccess(ctx)
            val paused = _state.value.paused
            val ours = ourEntries(ctx).isNotEmpty()
            val t0 = System.currentTimeMillis()
            if (t0 - beat > 30_000) {
                beat = t0
                Log.i(TAG, "watching=$watching front=${fg.pkg} ourServicesOn=$ours paused=$paused fastA11y=${TypingAccessibilityService.isRunning} serviceRunning=${AirBridgeService.isRunning} connected=${connected()}")
            }
            if (!watching) {
                // Even without usage access, a fast accessibility trigger may have paused us: respect speculative grace then restore.
                if (paused) {
                    val specUntil = speculativeUntil
                    if (specUntil == 0L || SystemClock.elapsedRealtime() >= specUntil) resume(ctx)
                    else { withTimeoutOrNull(500) { pollWake.receive() }; continue }
                }
                fg = Front(null, null); since = System.currentTimeMillis() - LOOKBACK_MS; firstLook = true
                withTimeoutOrNull(15_000) { pollWake.receive() }
                continue
            }
            if (!paused && !ours) {
                // Nothing to switch off: sleep until the services list changes (or a minute passes).
                fg = Front(null, null); since = System.currentTimeMillis() - LOOKBACK_MS; firstLook = true
                withTimeoutOrNull(60_000) { pollWake.receive() }
                continue
            }
            if (power?.isInteractive == false) {
                // Screen off: nothing can be in front. Put the services back if they were off for a payment, then sleep
                // until the screen is on again instead of polling.
                if (paused) resume(ctx)
                fg = Front(null, null); launcherPausedUntil = 0L
                awaitScreenOn(ctx, power)
                since = System.currentTimeMillis() - LOOKBACK_MS; firstLook = true
                continue
            }
            val now = System.currentTimeMillis()
            val overlap = if (firstLook) 0L else STEADY_OVERLAP_MS
            val (nextFg, launcherPaused) = foreground(stats, since - overlap, now, fg)
            fg = nextFg
            since = now
            firstLook = false
            val nowEl = SystemClock.elapsedRealtime()
            if (launcherPaused) launcherPausedUntil = nowEl + LAUNCH_BURST_MS

            val pay = PaymentApps.isPayment(fg.pkg)
            if (pay) {
                leftAt = 0L
                speculativeUntil = 0L
                // Every tick, not once: at process start the services may not have connected yet, and one may bind late.
                if (ours) pause(ctx, fg.pkg!!, speculative = false, source = "usage")
            } else if (_state.value.paused) {
                val specUntil = speculativeUntil
                if (specUntil > 0L) {
                    val otherAppOpened = fg.pkg != null && fg.pkg !in homePackages && fg.pkg !in PaymentFront.OVERLAYS
                    if (otherAppOpened) {
                        // A different non-launcher app came forward instead of the banking app: drop the speculative hold.
                        speculativeUntil = 0L
                        leftAt = System.currentTimeMillis()
                    } else if (nowEl < specUntil) {
                        // Still inside the cold-start grace window after an icon tap: wait for the banking app to appear.
                        leftAt = 0L
                    } else {
                        // Cold-start window expired without the banking app opening: restore right away.
                        speculativeUntil = 0L
                        resume(ctx)
                        leftAt = 0L
                    }
                } else {
                    val n = System.currentTimeMillis()
                    if (leftAt == 0L) leftAt = n
                    if (n - leftAt >= GRACE_MS) { resume(ctx); leftAt = 0L }
                }
            }
            val pausedNow = _state.value.paused
            val burst = !pausedNow && nowEl < launcherPausedUntil
            val onLaunchSurface = PaymentLaunchMatch.isLaunchSurface(fg.pkg, homePackages)
            val hasFastA11y = TypingAccessibilityService.isRunning
            val waitMs = when {
                pausedNow -> 300L
                burst -> 35L
                onLaunchSurface -> if (hasFastA11y) 200L else 75L
                else -> if (hasFastA11y) 400L else 150L
            }
            withTimeoutOrNull(waitMs) { pollWake.receive() }
        }
    }

    private suspend fun awaitScreenOn(ctx: Context, power: PowerManager?) {
        var cont: kotlinx.coroutines.CancellableContinuation<Unit>? = null
        val r = object : BroadcastReceiver() {
            override fun onReceive(c: Context?, i: Intent?) { cont?.let { if (it.isActive) it.resume(Unit) } }
        }
        ContextCompat.registerReceiver(ctx, r, IntentFilter(Intent.ACTION_SCREEN_ON), ContextCompat.RECEIVER_NOT_EXPORTED)
        try {
            suspendCancellableCoroutine { c ->
                cont = c
                // The screen may have come on between the check and the registration.
                if (power?.isInteractive != false && c.isActive) c.resume(Unit)
            }
        } finally {
            try { ctx.unregisterReceiver(r) } catch (_: Exception) {}
        }
    }

    /**
     * The activity in front after replaying the usage events in [from]..[to] on top of [current], plus whether
     * a Home launcher just emitted `ACTIVITY_PAUSED` (signalling an app launch is in flight right now).
     */
    private fun foreground(stats: UsageStatsManager?, from: Long, to: Long, current: Front): Pair<Front, Boolean> {
        stats ?: return current to false
        var fg = current
        var launcherPaused = false
        val homes = homePackages
        try {
            val ev = stats.queryEvents(from, to)
            val e = UsageEvents.Event()
            while (ev.hasNextEvent()) {
                ev.getNextEvent(e)
                if (e.eventType == 2 && e.packageName in homes) launcherPaused = true
                fg = PaymentFront.next(fg, e.eventType, e.packageName, e.className)
            }
        } catch (t: Throwable) { Log.w(TAG, "usage events", t) }
        return fg to launcherPaused
    }

    // ------------------------------------------------------------------ switching

    private fun ourEntries(ctx: Context): List<String> =
        EnabledServices.ours(Settings.Secure.getString(ctx.contentResolver, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES), ctx.packageName)

    private fun leftover(ctx: Context): List<String> = EnabledServices.split(prefs(ctx).getString(PREF_REMOVED, null))

    /** The entries AirBridge took out itself (payment app, no device) and will put back. */
    fun removedEntries(ctx: Context): List<String> = leftover(ctx)

    /** A payment app is opening or in front: services off immediately (only when we can restore them ourselves). */
    private fun pause(ctx: Context, app: String, speculative: Boolean, source: String) {
        val t0 = SystemClock.elapsedRealtime()
        synchronized(lock) {
            if (!canSwitchSecurely(ctx) || !AirBridgeService.isRunning) return
            val cr = ctx.contentResolver
            val cur = Settings.Secure.getString(cr, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES)
            val (next, removed) = EnabledServices.remove(cur, ctx.packageName)
            if (removed.isEmpty()) return
            // In-memory prefs update first via apply() (< 0.1 ms, zero fsync stall) so A11yKeeper sees removedEntries()
            // before putString fires its ContentObserver, while still queuing disk persistence immediately.
            val prev = leftover(ctx)
            val all = (prev + removed).distinct()
            prefs(ctx).edit().putString(PREF_REMOVED, all.joinToString(":")).putString(PREF_REASON, REASON_PAYMENT).apply()
            val ok = try { Settings.Secure.putString(cr, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES, next) } catch (_: Exception) { false }
            if (ok) {
                DevOptions.switchOff(ctx)
                speculativeUntil = if (speculative) SystemClock.elapsedRealtime() + SPECULATIVE_GRACE_MS else 0L
                _state.value = State(paused = true, app = app)
                pollWake.trySend(Unit)
                Log.i(TAG, "paused ${removed.size} service(s) for $app via $source in ${SystemClock.elapsedRealtime() - t0}ms")
                return
            }
            if (prev.isEmpty()) prefs(ctx).edit().remove(PREF_REMOVED).remove(PREF_REASON).apply()
            else prefs(ctx).edit().putString(PREF_REMOVED, prev.joinToString(":")).apply()
        }
    }

    /** The payment app left. Back on, unless no device is connected and idle-off is allowed: then they stay off. */
    private fun resume(ctx: Context) = synchronized(lock) {
        speculativeUntil = 0L
        DevOptions.restore(ctx)
        if (!connected() && idleAllowed(ctx) && leftover(ctx).isNotEmpty() && canSwitchSecurely(ctx)) {
            prefs(ctx).edit().putString(PREF_REASON, REASON_IDLE).apply()
            _state.value = State(idleOff = true)
            Log.i(TAG, "payment app left, no device connected: services stay off")
            return@synchronized
        }
        restoreEntries(ctx)
    }

    /** Puts our entries back (what [leftover] says) and clears the state. False if it could not and should be retried. */
    private fun restoreEntries(ctx: Context): Boolean = synchronized(lock) {
        speculativeUntil = 0L
        DevOptions.restore(ctx)
        val cr = ctx.contentResolver
        val removed = leftover(ctx)
        if (removed.isNotEmpty()) {
            val cur = Settings.Secure.getString(cr, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES)
            val next = EnabledServices.restore(cur, removed)
            val ok = try {
                Settings.Secure.putString(cr, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES, next) &&
                    Settings.Secure.putInt(cr, Settings.Secure.ACCESSIBILITY_ENABLED, 1)
            } catch (t: Throwable) { Log.w(TAG, "restore refused", t); false }
            if (ok) {
                prefs(ctx).edit().remove(PREF_REMOVED).remove(PREF_REASON).apply()
                Log.i(TAG, "restored ${removed.size} service(s)")
            } else if (!canSwitchSecurely(ctx)) {
                prefs(ctx).edit().remove(PREF_REMOVED).remove(PREF_REASON).apply()
            } else return@synchronized false
        }
        _state.value = State()
        true
    }

    /** No device for a minute: services off until one connects. False if nothing was done. */
    private fun enterIdleOff(ctx: Context): Boolean = synchronized(lock) {
        if (!canSwitchSecurely(ctx)) return@synchronized false
        if (connected() || _state.value.paused) return@synchronized false
        val cr = ctx.contentResolver
        val cur = Settings.Secure.getString(cr, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES)
        val (next, removed) = EnabledServices.remove(cur, ctx.packageName)
        if (removed.isEmpty()) return@synchronized false
        val prev = leftover(ctx)
        val all = (prev + removed).distinct()
        prefs(ctx).edit().putString(PREF_REMOVED, all.joinToString(":")).putString(PREF_REASON, REASON_IDLE).apply()
        val ok = try { Settings.Secure.putString(cr, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES, next) } catch (_: Exception) { false }
        if (!ok) {
            if (prev.isEmpty()) prefs(ctx).edit().remove(PREF_REMOVED).remove(PREF_REASON).apply()
            else prefs(ctx).edit().putString(PREF_REMOVED, prev.joinToString(":")).apply()
            return@synchronized false
        }
        Log.i(TAG, "no device connected for a minute: ${removed.size} service(s) off until one connects")
        _state.value = State(idleOff = true)
        stopPoll()
        true
    }

    /** The user switched our services on by hand while they were off for lack of a device: that is the new normal. */
    private fun adoptManual(ctx: Context) = synchronized(lock) {
        prefs(ctx).edit().remove(PREF_REMOVED).remove(PREF_REASON).apply()
        _state.value = State()
    }

    private fun prefs(ctx: Context) = ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
}
